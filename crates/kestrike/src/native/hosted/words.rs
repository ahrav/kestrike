//! The request words of the program `kestrike-client`: the channel a served start listens on, the steps it runs through its runtime's public handle, and what a process apart reads of them.
//!
//! Invariants owned by this module:
//!
//! - ONE LINE EACH WAY: a connection to the state directory's socket carries one request frame and one reply frame, in the containment channel's framing and through that channel's one reader, [`read_frame`]. A request's line is the words of its step, as the command line gave them, and the service reads them with the program's own reader of words, so the channel has no grammar of its own. A reply's line is `ok` or `failed` and then `key=value` pairs, as a record's line; a failed reply's first pair is `code`, `check:` with the name of the fact that did not hold. A reply that would pass the frame is answered by a failed one whose code is `check:frame`, and a step whose asker closed its end ahead of it is not run. The frame bounds what a start keeps as well: once the puts it keeps stand at the frame's length, every status reads `check:frame`, and a `put` is then refused ahead of its submit with that code, so neither the kept fact nor the objects it published grow further. A frame has one bound for all its reads or writes: at the service a request's frame from its accept and a reply's line from its first write, and on the asking side one bound for the whole exchange, the connect, the request's line and the reply. A word connects only to an entry it read through the directory it holds, with no link followed, that is a socket of root's or of its own user's and that neither its group nor others can write; and it takes a reply as passed only where its first word is `ok`, whole.
//! - THE WORDS HOLD NO REQUEST LOGIC: every request is a call of the public [`Handle`], and the request driver behind it decides each outcome. A step submits, waits on the ticket and reads the completion. It submits again only what the contract says did not start: a call the table refused `Busy`, and a request that ended `OwnerUnavailable`, of which nothing was sent, each until the step's limit. The word `put` is beside that a caller that puts again by its own decision, as a service does behind an owner change: behind an attempt that ended otherwise than `Published`, `Stopped` or `Contained` it rests [`REST`] and submits the same key, version and bytes as a new write ([`again`]), and so it does behind an attempt that ended `Published` under a session it did not read, until one attempt ends `Published` with one session at both of the word's reads of it or the step's limit leaves no time for a further one ([`put_again`]). An attempt is one call of [`settled`], which offers again every [`AGAIN`] what did not start, and the word rests between two attempts. Neither the driver nor the handle sends a put again. The service is the one writer of its keys and sends the same bytes each time, so its new write has no other writer to be ordered with. The words `replace` and `purge-replace` send other bytes under a key, and the service orders them itself: a word names an object that no word replaced, so the later bytes go out under a key once; the owner grants one attempt of a key at a time, whatever its version ([`crate::storage::Storage::begin_fill`]), so the word's put begins behind the end of every attempt of the `put` ahead of it; and the word `put` is turned away for an object that a word replaced, so no first bytes follow the later ones.
//! - WHAT A STEP PASSES ON: a put passes only as `Published`, a get only as `Complete` with the object's exact bytes and metadata length, and a miss only as `Missing`, which the owner decided. Every other ending fails its step: an expiry, a refusal and a failure are no miss. One `Missing` passes a `get`: once the service saw an owner change, a put published by another endpoint, under another owner boot nonce or under another tenure than the put before it, the step passes where each object put from that change on reads exact, at each place of the walk it stands at, and each other object, the fill set among them, reads exact or `Missing`. A cache's owner that starts cold holds nothing an earlier tenure held, and such a miss costs a read of the origin and loses nothing; every other ending, and other bytes, fail the step as before. A key that the word `replace` or `purge-replace` put a second time stands once in that walk, at the place of its first put, and is held to its later bytes. Its fact names what came back, the later bytes, the first ones or nothing, and the step counts the three in its fact `replaced`. The first bytes fail the step: by `check:purged` behind a purge, whatever the step was told, since an acknowledged invalidate ends the service of its version for good, and by `check:earlier` behind a replace, unless the key may read what a cold owner gives and the step was told that the earlier owner was killed ([`fault`]).
//! - THE SEED GIVES EVERY BYTE: an object's key and its bytes are the content generator's bytes for the object's number and generation ([`crate::soak::content`]), and the generation is the seed's, for a `put` the seed plus the cycle. The words `replace` and `purge-replace` put an object a second time under its key, with the generator's bytes behind those of its first put ([`Object::later`]). A step and `check requests` each derive them from their own words, so the check holds the service's reads to bytes it formed itself. The set of puts a start made is no word of the check: it takes that set from the status and holds each put to the generation its seed and cycle give. The owner behind a put is no word of the check either: the service reads it for each put it published, from the put's deciding endpoint and that endpoint's row, where the session is read ahead of the submit of the request that published and behind its completion, and its status states it for the last two such puts, which the check under an event arm holds to the owner change its arm names.
//! - A LOADED STOP REPLIES BEHIND THE END RECORD: the word `loaded-stop` publishes one object for its gets to read, then submits its load, one put and then its gets, keeps their tickets, waits for no terminal of the load, and hands the tickets to the start, which stops its runtime by the one stop. The reply goes out once the release ran and the start made its attempt at the end record, with each request's outcome, whether its admission was published, and the three counts the start took; where the engine had not counted each get's first send ahead of the stop, the reply fails with `check:sent`, and where that attempt published no record, or the record's verdict is not `ok`, it fails with `check:end`. Where the stop returned on a containment's notice with no release, as where the port's stop stays unproven and the start's supervisor is asked, the start attempts no end record: the reply is the contained one, and it goes out ahead of the starter's park with no attempt at that record ahead of it. Where the stop joined its polling thread and its release shows no proven stop, the runtime is contained as well: the reply is the contained one, behind the start's attempt at its end record. Where the network function also stayed in reach there, the starter parks behind that attempt and ahead of the reply. One input takes the reply of a stop that returned on the notice away as well: a turn that unwound contained the runtime while the `serve` was up, and the release behind that unwind left the function read in reach, so the polling thread armed the starter's half of the hold. The loaded stop's stop then returns on the containment's notice, and the starter parks inside it with that half's notice, so the asker reads no reply.
//! - A CONTAINED RUNTIME ANSWERS ONE ERROR: once the runtime is contained, every step's reply, `status` among them, is `failed` with the one code `check:contained` and no other pair, whatever the step's requests read: each of them ended `Contained` or was refused so, and no fact of a contained runtime is passed on as a step's own. The service reads the containment through its handle, behind the step, and submits nothing for the reading.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kept_threads::{Kept, forget_payload};
use sha2::{Digest, Sha256};

use super::super::containment::{FRAME, read_frame};
use super::{
    Completion, Handle, HeldDirectory, Outcome, Record, Refused, Submitted, TOLD, TURN, Taken,
    Ticket, Trusted, Words, above, count_of, less, lower, number, owned,
};
use crate::net::ActiveSession;
use crate::net::driver::Refusal;

#[cfg(test)]
thread_local! {
    /// The first worker of a threaded step on the calling thread that asks the system for a stack no address space holds, so the system refuses its thread and those of the workers behind it: the cases' control of a worker that does not start.
    pub(super) static UNSTARTED: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// What a case gives the service on the calling thread for its next accepts, in their order and ahead of its listener's own: the seam through which a case makes an accept fail.
    pub(crate) static ACCEPTS: std::cell::RefCell<std::collections::VecDeque<std::io::Result<UnixStream>>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    /// What a case runs on the calling thread behind the next attempt of the word `put` that ended `Published`, ahead of the word's second read of the rows: the seam through which a case lets a session's activation fall between a put's reply and that read.
    pub(super) static PUBLISHED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// What a case runs on the calling thread behind each read of the rows that the word `put` makes ahead of a submit, ahead of that submit's lend: the seam through which a case lets a session's activation fall between that read and the table's taking of the submit.
    pub(super) static READ: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    /// Whether the gets of a threaded step on the calling thread run one behind the other: each worker then holds one lock around each of its gets, from ahead of its submit to behind its wait. The seam through which a case makes threads whose every get is exact hold no two gets at one time.
    pub(super) static APART: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The barrier each get of a threaded step on the calling thread stands at, behind the return of its submit and ahead of its wait: the seam through which a case holds two gets under way at one time, by no clock.
    pub(super) static HELD: std::cell::RefCell<Option<std::sync::Arc<std::sync::Barrier>>> = const { std::cell::RefCell::new(None) };
}

/// The state directory's entry a served start listens at.
pub(crate) const SOCKET: &str = "requests";
/// The state directory's entry in which a served start binds its socket ahead of its place: a directory only the start's user enters.
const STAGING: &str = "requests.new";
/// The requests a served start's table holds at the least, which bounds a step's threads and a loaded stop's gets; the table holds the words' slots where they are more.
pub(crate) const ENTRIES: u32 = 8;
/// The metadata bytes every object of the exercise opens with, and the caps of the served start's table: the fill set's largest object fits one entry.
pub(crate) const METADATA: u32 = 48;
pub(crate) const BODY_CAP: u32 = 1 << 18;
/// The body lengths of the fill set, the objects numbered from 1.
const FILL: [u32; 4] = [8_192, 15_743, 200_000, 241_011];
/// The body length of the object a `put` publishes, and the numbers of such objects: a put's place in its cycle is added to the first.
const PUT: u32 = 30_000;
const PUT_FIRST: u8 = 100;
const PUT_LAST: u8 = ABSENT - 1;
/// The number of the object no step puts.
const ABSENT: u8 = 255;
/// The time to live every put asks, in milliseconds, and its cache version: a cycle begins on a wiped store. The life is six hours because an exercise with a change of owner in its middle has to end inside an object's life: a get behind that life misses, and the miss does not say whether the change of owner or the clock took the object.
const TTL_MS: u32 = 21_600_000;
const VERSION: u64 = 1;
/// How long a step waits ahead of a request it submits again.
const AGAIN: Duration = Duration::from_millis(1);
/// How long the word `put` rests between two attempts: ahead of the new write it submits behind an attempt that did not publish, and behind one that ended `Published` under a session the word did not read.
const REST: Duration = Duration::from_millis(5);
/// How long a word waits for its reply beyond its step's limit: a loaded stop's reply stands behind the release and the end record.
const BEYOND: Duration = Duration::from_secs(60);
/// The cache version at which the words `replace` and `purge-replace` put an object's later bytes: the one above [`VERSION`], which is the one version the purge of `purge-replace` names.
const LATER: u64 = 2;
/// The fewest gets under way at one time that pass the threaded step, and so the fewest threads its words take: fewer show no two gets together.
const TOGETHER: u32 = 2;

/// Which of an object's two writes a request holds: the one every put of the fill set and of the word `put` makes, at [`VERSION`] with [`Object::bytes`], or the one that replaces it, at [`LATER`] with [`Object::later`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Take {
    First,
    Later,
}

/// One object of the exercise: the content generator's number and generation, which give its key and its bytes, and its body's length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Object {
    number: u8,
    generation: u32,
    body: u32,
}

impl Object {
    /// The fill set of `seed`.
    pub(crate) fn fill(seed: u32) -> [Self; 4] {
        let mut number = 0;
        FILL.map(|body| {
            number += 1;
            Self {
                number,
                generation: seed,
                body,
            }
        })
    }

    /// The object the `put` at `place` of `cycle` publishes; a request's words hold `place` below the absent object's number.
    pub(crate) fn put(seed: u32, cycle: u32, place: u8) -> Self {
        Self {
            number: PUT_FIRST + place,
            generation: seed.wrapping_add(cycle),
            body: PUT,
        }
    }

    /// The object whose key no step of `seed` puts.
    pub(crate) fn absent(seed: u32) -> Self {
        Self {
            number: ABSENT,
            generation: seed,
            body: 0,
        }
    }

    /// The object a fact names as `<number>.<generation>`; `None` for a name no step writes.
    fn named(name: &str) -> Option<Self> {
        let (number, generation) = name.split_once('.')?;
        let (number, generation): (u8, u32) = (number.parse().ok()?, generation.parse().ok()?);
        let body = match number {
            1..=4 => FILL[usize::from(number) - 1],
            PUT_FIRST..=PUT_LAST => PUT,
            _ => return None,
        };
        let object = Self {
            number,
            generation,
            body,
        };
        (object.name() == name).then_some(object)
    }

    fn name(self) -> String {
        format!("{}.{}", self.number, self.generation)
    }

    /// THE SEED GIVES EVERY BYTE: the generator's first 32 bytes are the key.
    pub(crate) fn key(self) -> [u8; 32] {
        let mut key = [0; 32];
        key.copy_from_slice(&crate::soak::content(self.number, self.generation, 32));
        key
    }

    /// The object's bytes, metadata then body: the generator's bytes behind the key's.
    pub(crate) fn bytes(self) -> Vec<u8> {
        let len = 32 + METADATA as usize + self.body as usize;
        crate::soak::content(self.number, self.generation, len).split_off(32)
    }

    /// The bytes a replace puts under the object's key, metadata then body: the generator's bytes behind those of [`bytes`](Self::bytes), of the same two lengths. THE SEED GIVES EVERY BYTE: a step and `check requests` each form them from the seed alone.
    pub(crate) fn later(self) -> Vec<u8> {
        let len = METADATA as usize + self.body as usize;
        crate::soak::content(self.number, self.generation, 32 + 2 * len).split_off(32 + len)
    }
}

/// The SHA-256 of `bytes` behind their metadata's length, as 64 hexadecimal digits: what a get's fact carries of the object it returned.
fn digest(metadata_len: u32, bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(metadata_len.to_be_bytes());
    hash.update(bytes);
    let digits = |byte: &u8| format!("{byte:02x}");
    hash.finalize().iter().map(digits).collect()
}

/// One request word of the program, as the words of its step give it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    /// Puts the fill set.
    Fill { seed: u32, limit: Duration },
    /// Puts one further object. An object that a word of this service replaced is turned away with no request sent.
    Put {
        seed: u32,
        cycle: u32,
        place: u8,
        limit: Duration,
    },
    /// Reads the fill set and each object a `put` of this service published, a replaced one once; `killed` is the word that the earlier owner was killed.
    Get {
        seed: u32,
        killed: bool,
        limit: Duration,
    },
    /// Puts the later bytes, at the later version, under the key of an object that a `put` of this service published and that it has not replaced; under `purge` it first invalidates the key's first version.
    Replace {
        seed: u32,
        cycle: u32,
        place: u8,
        purge: bool,
        limit: Duration,
    },
    /// Reads the key no step puts.
    Miss { seed: u32, limit: Duration },
    /// `gets` gets of the fill set from `threads` threads, each with a clone of the handle.
    Concurrent {
        seed: u32,
        threads: u32,
        gets: u32,
        limit: Duration,
    },
    /// The facts of the steps so far.
    Status,
    /// One put and then `gets` gets, and the stop behind their first sends or at the limit, whichever comes first: a loaded stop the reader admits always stops the start, and its reply grades the load.
    LoadedStop {
        seed: u32,
        gets: u32,
        limit: Duration,
    },
}

impl Ask {
    /// The words `step` takes beside `--state`; `None` for a first word that names no request.
    pub(crate) fn known(step: &str) -> Option<&'static [&'static str]> {
        Some(match step {
            "fill" | "miss" => &["--seed", "--limit-ms"],
            "get" => &["--seed", "--limit-ms", "--ended"],
            "put" | "replace" | "purge-replace" => &["--seed", "--cycle", "--place", "--limit-ms"],
            "concurrent-gets" => &["--seed", "--threads", "--gets", "--limit-ms"],
            "status" => &[],
            "loaded-stop" => &["--seed", "--gets", "--limit-ms"],
            _ => return None,
        })
    }

    /// The request `step` names with `words`, which [`known`](Self::known) of `step` admitted. The command line and the channel's line are both read here, so each refuses what the other refuses, words behind `--` among them.
    ///
    /// # Errors
    ///
    /// The word that is missing, repeated or outside its range, as a sentence.
    pub(super) fn read(step: &str, words: &Words) -> Result<Self, String> {
        if words.rest.is_some() {
            return Err(format!("{step} takes no words behind --"));
        }
        let seed = || words.parsed("--seed", number::<u32>);
        let limit = || {
            let millis = |text: &str| number::<u64>(text).filter(|millis| *millis > 0);
            (words.parsed("--limit-ms", millis)).map(Duration::from_millis)
        };
        let place = || {
            words.parsed("--place", |place| {
                number(place).filter(|place| *place <= PUT_LAST - PUT_FIRST)
            })
        };
        Ok(match step {
            "fill" => Self::Fill {
                seed: seed()?,
                limit: limit()?,
            },
            "put" => Self::Put {
                seed: seed()?,
                cycle: words.parsed("--cycle", number)?,
                place: place()?,
                limit: limit()?,
            },
            "replace" | "purge-replace" => Self::Replace {
                seed: seed()?,
                cycle: words.parsed("--cycle", number)?,
                place: place()?,
                purge: step == "purge-replace",
                limit: limit()?,
            },
            "get" => Self::Get {
                seed: seed()?,
                killed: killed(words)?,
                limit: limit()?,
            },
            "miss" => Self::Miss {
                seed: seed()?,
                limit: limit()?,
            },
            "concurrent-gets" => {
                let seed = seed()?;
                let (threads, gets) = shape(words)?;
                Self::Concurrent {
                    seed,
                    threads,
                    gets,
                    limit: limit()?,
                }
            }
            "loaded-stop" => Self::LoadedStop {
                seed: seed()?,
                gets: words.parsed("--gets", |gets| {
                    number(gets).filter(|gets| (1..ENTRIES).contains(gets))
                })?,
                limit: limit()?,
            },
            _ => Self::Status,
        })
    }

    /// The request a channel's `line` names: its step and the step's words, read as the command line's are.
    fn of(line: &str) -> Result<Self, String> {
        let mut words = line.split(' ').map(OsString::from);
        let step = words.next().unwrap_or_default();
        let step = step.to_str().unwrap_or_default();
        let known = Self::known(step).ok_or_else(|| format!("{step:?} names no request"))?;
        Self::read(step, &Words::read(words, known)?)
    }

    /// How long the asking word waits for its reply: the step's limit and [`BEYOND`].
    pub(crate) fn wait(self) -> Duration {
        let limit = match self {
            Self::Fill { limit, .. }
            | Self::Put { limit, .. }
            | Self::Get { limit, .. }
            | Self::Replace { limit, .. }
            | Self::Miss { limit, .. }
            | Self::Concurrent { limit, .. }
            | Self::LoadedStop { limit, .. } => limit,
            Self::Status => Duration::ZERO,
        };
        limit.saturating_add(BEYOND)
    }
}

/// The threads and the gets of the threaded step, as `--threads` and `--gets` give them to the step and to `check requests` alike: [`TOGETHER`] to [`ENTRIES`] threads, since the step shows gets under way at one time and one thread's gets show none, and no fewer gets than threads, so each thread makes a get and the count of threads a fact states is the count that read.
///
/// # Errors
///
/// The word that is missing, repeated or outside that range, as a sentence.
pub(super) fn shape(words: &Words) -> Result<(u32, u32), String> {
    let threads = words.parsed("--threads", |threads| {
        number(threads).filter(|threads| (TOGETHER..=ENTRIES).contains(threads))
    })?;
    let gets = words.parsed("--gets", |gets| {
        number(gets).filter(|gets| *gets >= threads)
    })?;
    Ok((threads, gets))
}

/// Whether `words` say that the earlier owner was killed, as `--ended killed` says it to the step `get` and to `check requests` alike. The word can be left out, and it takes `killed` alone: no text states what an orderly stop leaves, so no word names one.
///
/// # Errors
///
/// The word given twice or with another value, as a sentence.
pub(super) fn killed(words: &Words) -> Result<bool, String> {
    match words.all("--ended").next() {
        Some(_) => words.parsed("--ended", |ended| (ended == "killed").then_some(true)),
        None => Ok(false),
    }
}

/// The instant `limit` from now on `handle`'s clock: the deadline of each request of a step.
fn deadline(handle: &Handle, limit: Duration) -> u64 {
    let limit = u64::try_from(limit.as_micros()).unwrap_or(u64::MAX);
    handle.now_us().saturating_add(limit)
}

/// How one request of a step ended: its completion, or the cause that refused its submit; `None` for a ticket that named no request.
type Ended = Option<Result<Completion, Refusal>>;

/// Submits a request through `submit` and waits for its completion. THE WORDS HOLD NO REQUEST LOGIC: a call the table refused `Busy` and a request that ended `OwnerUnavailable` did not start, and each is submitted again every [`AGAIN`] while that leaves time ahead of `deadline_us`.
fn settled(
    handle: &Handle,
    deadline_us: u64,
    submit: impl FnMut() -> Result<Submitted, Refused>,
) -> Ended {
    settled_by(handle, deadline_us, submit, |ticket| handle.wait(ticket))
}

/// [`settled`] with the wait for a submitted request as `wait` makes it: the threaded step counts its gets under way around that wait ([`UnderWay`]).
fn settled_by(
    handle: &Handle,
    deadline_us: u64,
    mut submit: impl FnMut() -> Result<Submitted, Refused>,
    mut wait: impl FnMut(Ticket) -> Taken,
) -> Ended {
    loop {
        let ended = match submit() {
            Ok(submitted) => match wait(submitted.ticket) {
                Taken::Done(completion) => Ok(completion),
                // A wait answers no `Pending`, and a ticket this call alone holds names its request.
                Taken::Pending | Taken::Gone => return None,
            },
            Err(refused) => Err(refused.cause),
        };
        let unstarted = match &ended {
            Ok(completion) => completion.outcome() == Outcome::OwnerUnavailable,
            Err(cause) => *cause == crate::net::driver::Refusal::Busy,
        };
        let again_us = u64::try_from(AGAIN.as_micros()).unwrap_or(u64::MAX);
        if !unstarted || handle.now_us().saturating_add(again_us) >= deadline_us {
            return Some(ended);
        }
        std::thread::sleep(AGAIN);
        // A sleep that ran late gives no leave to submit at or behind the deadline.
        if handle.now_us() >= deadline_us {
            return Some(ended);
        }
    }
}

/// Whether the word `put` submits its object again behind an attempt by that attempt's ending alone, which is `outcome`. THE WORDS HOLD NO REQUEST LOGIC: a put that is `Published` asks no new write by its ending, and a runtime that stopped or was contained takes no further request, so by its ending the word ends on each of the three; behind every other ending the caller decides on a new write, a failed put of any status and a put that may have published among them. Behind a `Published` attempt [`put_again`] decides by the session it read.
fn again(outcome: Outcome) -> bool {
    match outcome {
        Outcome::Published | Outcome::Stopped | Outcome::Contained => false,
        Outcome::Complete
        | Outcome::Missing
        | Outcome::Acknowledged
        | Outcome::NotStarted
        | Outcome::Failed
        | Outcome::Pressure
        | Outcome::Unknown
        | Outcome::OwnerUnavailable
        | Outcome::Expired
        | Outcome::Cancelled => true,
    }
}

/// What an endpoint's row holds of its session, as the last finished turn left it: the count of the activating READYs the endpoint's client accepted, and its active session.
type Seen = (u64, Option<ActiveSession>);

/// What each endpoint's row holds of its session at this call, in endpoint order.
fn sessions(handle: &Handle) -> Vec<Seen> {
    let seen = |row: &crate::net::driver::PeerRow| (row.session.activations, row.session.active);
    handle.peers_with(|rows| rows.iter().map(seen).collect())
}

/// The word `put`: puts `object` through [`settled`], and rests [`REST`] and puts it again, the same key, version and bytes under the step's one deadline, behind each attempt whose ending [`again`] names and behind each attempt that ended `Published` under a session the word did not read, while that leaves time ahead of `deadline_us`. The words `replace` and `purge-replace` put through this loop as well: `take` names the write, and each attempt of one call holds that one. An attempt is one call of [`settled`], also one whose every submit the table refused, and the rest stands between two attempts whatever the first of them ended as. Returns the ending of its last attempt that ended `Published`, where one did, with the owner that published it, and else the last attempt's ending, so the ending it returns need not be its last attempt's; the count of attempts; and for a put that did not publish the owner's status of the latest attempt that ended `Failed`: an attempt behind it can end undecided at the step's limit. A submit the table refused for another cause than `Busy` ends the word, as it ends a step.
///
/// The session is read ahead of the submit of the request that published and behind its completion: the rows are read ahead of each submit of an attempt, of which the last reading is kept, and again behind a `Published` completion. [`settled`] offers a put again while the table refuses it `Busy` or it ends `OwnerUnavailable`, so the request that publishes can be a later submit than the attempt's first, and a session can be activated between two of them: the reading ahead is the one of the submit that was sent. [`Publisher::of`] states a session only where both readings hold the same one: a row read behind the reply alone can be of a later session than the one that published.
///
/// Where the two readings differ the put is published and the word did not read its session, as where one was activated between the read ahead and the table's taking of the submit, or behind the reply. A start that keeps such a put sees no owner change at its endpoint ([`Publisher::changed`]), and its `get` behind an owner relaunched there fails on what the cold owner misses. So the word puts the object again, until one attempt holds one session at both of its reads, and states that attempt's owner, which answered that attempt's request. A further attempt is a new write. Where it publishes, it costs the rest and one more put of the object: an owner publishes a put of a key and version that it published, and where the session came behind the reply, the attempt is the first write of the object to that session's owner. It need not publish: an owner can refuse it, as one whose index shard's fill serials are spent does, and the word then puts again until its step's limit and returns the attempt that published. More than one further attempt can publish, where a session is activated inside a later attempt as well. And the session that both reads hold in the end need not be another owner's than the one whose put the word read no session for: a READY of the same owner activates a session too.
///
/// The word still returns a put that published with no session read, and the start then sees no owner change at its endpoint, where the word ends ahead of an attempt that publishes with one session at both reads: at an attempt that ends `Stopped` or `Contained`, at a submit the table refuses for another cause than `Busy`, and at the step's limit. The word makes no further attempt where its rest of 5 ms would reach the deadline, so at the limit that asks a limit that ends within the rest behind the word's second read of the attempt, or ahead of the first later attempt that publishes with one session at both reads.
fn put_again(
    handle: &Handle,
    object: Object,
    take: Take,
    deadline_us: u64,
) -> (Ended, Option<Publisher>, u32, Option<u16>) {
    let rest_us = u64::try_from(REST.as_micros()).unwrap_or(u64::MAX);
    let (mut attempts, mut refused) = (0_u32, None);
    // The latest attempt that ended `Published` under a session the word did not read, with its owner.
    let mut unread = None;
    loop {
        attempts = attempts.saturating_add(1);
        let mut ahead = Vec::new();
        let ended = settled(handle, deadline_us, || {
            ahead = sessions(handle);
            #[cfg(test)]
            READ.with_borrow_mut(|act| act.iter_mut().for_each(|act| act()));
            lend_put(handle, object, take, deadline_us)
        });
        let publisher = match &ended {
            Some(Ok(published)) if published.outcome() == Outcome::Published => {
                #[cfg(test)]
                if let Some(act) = PUBLISHED.take() {
                    act();
                }
                Some(Publisher::of(published, &ahead, &sessions(handle)))
            }
            _ => None,
        };
        if let Some(Ok(failed)) = &ended
            && failed.outcome() == Outcome::Failed
        {
            refused = failed.status().or(refused);
        }
        // A put that published under a session the word did not read is put again, as one whose ending `again` names.
        let more = match publisher {
            Some(publisher) => publisher.session.is_none(),
            None => matches!(&ended, Some(Ok(completion)) if again(completion.outcome())),
        };
        if more && handle.now_us().saturating_add(rest_us) < deadline_us {
            std::thread::sleep(REST);
            // A sleep that ran late gives no leave to submit at or behind the deadline.
            if handle.now_us() < deadline_us {
                if let Some(publisher) = publisher {
                    unread = Some((ended, publisher));
                }
                continue;
            }
        }
        // An attempt that published stands ahead of each later one that did not.
        return match (publisher, unread) {
            (Some(publisher), _) => (ended, Some(publisher), attempts, None),
            (None, Some((published, publisher))) => (published, Some(publisher), attempts, None),
            (None, None) => (ended, None, attempts, refused),
        };
    }
}

/// How `ended` reads in a fact: the outcome's name, `Refused` with the cause's name, or `Gone`.
fn outcome(ended: &Ended) -> String {
    match ended {
        Some(Ok(completion)) => format!("{:?}", completion.outcome()),
        Some(Err(cause)) => format!("Refused{cause:?}"),
        None => "Gone".to_owned(),
    }
}

/// Whether `ended` is a completion of `outcome`.
fn is(ended: &Ended, outcome: Outcome) -> bool {
    matches!(ended, Some(Ok(completion)) if completion.outcome() == outcome)
}

/// The microseconds from the call that submitted `ended`'s request to its end, on the runtime's clock; zero for a request with no completion.
fn took(ended: &Ended) -> u64 {
    match ended {
        Some(Ok(completion)) => (completion.end_us()).saturating_sub(completion.attempted_us()),
        _ => 0,
    }
}

fn joined(parts: impl Iterator<Item = String>) -> String {
    parts.collect::<Vec<_>>().join(",")
}

/// Lends an entry, writes the bytes of `object` that `take` names into it and submits its put at that write's version.
fn lend_put(
    handle: &Handle,
    object: Object,
    take: Take,
    deadline_us: u64,
) -> Result<Submitted, Refused> {
    let mut lent = handle.lend()?;
    let (version, bytes) = match take {
        Take::First => (VERSION, object.bytes()),
        Take::Later => (LATER, object.later()),
    };
    // An object that passes the entry's room is written in no part, and its put is then refused `Invalid` by its lengths' sum.
    let _ = lent.write(&bytes);
    let (key, now_us) = (object.key(), handle.now_us());
    lent.put(
        key,
        version,
        METADATA,
        object.body,
        TTL_MS,
        now_us,
        deadline_us,
    )
}

/// What a get of one object returned, against the write the start holds last under its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// The exact bytes of that write behind the object's metadata length.
    Exact,
    /// The exact bytes of the first put of a key that was replaced.
    Earlier,
    /// No object: the get ended `Missing`.
    Missing,
    /// Any other ending, and other bytes.
    Other,
}

/// How a get of one object read.
struct Got {
    /// What it returned.
    reading: Reading,
    /// Its fact, `<name>:<outcome>:<digest>`, with `-` for a get that returned no object. A get of a replaced key names what it returned behind that, as `:later`, `:earlier` or `:missing`, and names nothing for another ending and for other bytes.
    fact: String,
    /// The microseconds it took.
    us: u64,
    /// The instant a `Complete` get ended, on the runtime's clock.
    hit_us: Option<u64>,
}

/// The gets of the threaded step that are under way, and the most that were under way at one time. A get is under way from the return of the call that submitted it to the return of the call that waited for it. That is the caller's view: it says nothing of when the owner held the request.
#[derive(Default)]
struct UnderWay {
    /// The gets under way, and the most that were.
    counts: Mutex<(u32, u32)>,
    /// The barrier a case has each get stand at behind its count ([`HELD`]).
    #[cfg(test)]
    held: Option<std::sync::Arc<std::sync::Barrier>>,
}

impl UnderWay {
    /// Counts a get whose submit has returned.
    fn began(&self) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        counts.0 += 1;
        counts.1 = counts.1.max(counts.0);
        drop(counts);
        #[cfg(test)]
        if let Some(held) = &self.held {
            held.wait();
        }
    }

    /// Counts a get whose wait has returned.
    fn ended(&self) {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner).0 -= 1;
    }

    /// The most gets that were under way at one time.
    fn most(&self) -> u32 {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner).1
    }
}

/// The gate the threads of the threaded step meet at ahead of their first get: a thread stands here until each thread that started stands here too, so the threads' first gets are submitted together. Only threads that started are waited for, which the step tells the gate behind the making of its last thread, so a thread the system turned away holds nobody. The step's deadline ends the wait as well, which a thread looks at every [`AGAIN`].
#[derive(Default)]
struct Meet {
    /// The threads that stand at the gate, and the threads that started, once the step told them.
    stood: Mutex<(u32, Option<u32>)>,
    moved: Condvar,
}

impl Meet {
    /// Stands at the gate until each thread that started stands at it, or until `deadline_us` on `handle`'s clock.
    fn stand(&self, handle: &Handle, deadline_us: u64) {
        let mut stood = self.stood.lock().unwrap_or_else(PoisonError::into_inner);
        stood.0 += 1;
        self.moved.notify_all();
        while stood.1.is_none_or(|started| stood.0 < started) && handle.now_us() < deadline_us {
            let waited = self.moved.wait_timeout(stood, AGAIN);
            stood = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Tells the gate that `count` threads started: it waits for no other.
    fn started(&self, count: u32) {
        self.stood.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(count);
        self.moved.notify_all();
    }
}

/// A get of `object`, as [`Got`] holds it, held to the write `take` names: the one the start holds last under the object's key. A get of the threaded step is counted in `under_way` around its wait.
fn read(
    handle: &Handle,
    object: Object,
    take: Take,
    under_way: Option<&UnderWay>,
    deadline_us: u64,
) -> Got {
    let get = || {
        let submitted = handle.get(object.key(), handle.now_us(), deadline_us)?;
        if let Some(under_way) = under_way {
            under_way.began();
        }
        Ok(submitted)
    };
    let wait = |ticket| {
        let taken = handle.wait(ticket);
        if let Some(under_way) = under_way {
            under_way.ended();
        }
        taken
    };
    let ended = settled_by(handle, deadline_us, get, wait);
    let returned = match &ended {
        Some(Ok(completion)) if completion.outcome() == Outcome::Complete => Some(completion),
        _ => None,
    };
    // The expected bytes are formed only for a get that returned an object.
    let returns = |bytes: fn(Object) -> Vec<u8>| {
        returned.is_some_and(|returned| {
            (returned.metadata_len(), returned.bytes()) == (METADATA, bytes(object).as_slice())
        })
    };
    let reading = match take {
        Take::First if returns(Object::bytes) => Reading::Exact,
        Take::Later if returns(Object::later) => Reading::Exact,
        Take::Later if returns(Object::bytes) => Reading::Earlier,
        _ if is(&ended, Outcome::Missing) => Reading::Missing,
        _ => Reading::Other,
    };
    let named = match (take, reading) {
        (Take::Later, Reading::Exact) => ":later",
        (Take::Later, Reading::Earlier) => ":earlier",
        (Take::Later, Reading::Missing) => ":missing",
        _ => "",
    };
    let digest = returned.map_or("-".to_owned(), |returned| {
        digest(returned.metadata_len(), returned.bytes())
    });
    Got {
        reading,
        fact: format!("{}:{}:{digest}{named}", object.name(), outcome(&ended)),
        us: took(&ended),
        hit_us: returned.map(Completion::end_us),
    }
}

/// A step's reply: `ok` and `pairs` where the step passed, else `failed`, the code `check:` with `fact`, and `pairs`.
fn reply(passed: bool, fact: &str, pairs: Record) -> String {
    if passed {
        return pairs.line("ok");
    }
    let mut failed = Record::default().with("code", format_args!("check:{fact}"));
    failed.0.extend(pairs.0);
    failed.line("failed")
}

/// A CONTAINED RUNTIME ANSWERS ONE ERROR: the reply of every step of a contained runtime, the failed one whose code is `check:contained`, with no pair behind it.
pub(crate) fn contained() -> String {
    reply(false, "contained", Record::default())
}

/// The owner that published a put, as a status states it: the put's deciding endpoint, and of that endpoint's active session the owner boot nonce, its 16 bytes as one number with the first byte highest, and the tenure, its generation and then its epoch, which is the order tenures stand in. A value that was not read is `None`, and a status writes it as `-`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Publisher {
    endpoint: Option<u32>,
    session: Option<(u128, (u64, u32))>,
}

impl Publisher {
    /// The owner behind `published`, the completion of a put that ended `Published`: the endpoint whose reply decided the put, and that endpoint's session. The session is read ahead of the submit of the request that published and behind its completion: `ahead` and `behind` are the rows at those two readings. A turn writes the rows ahead of the terminals it decided, so the row behind is of the completion's turn or of a later one, and a later one can hold the session of a successor that published nothing of this put. So the session is stated only where the endpoint's count of activations and its active session are the same at both reads; where they differ, as where a session was activated between the submit's read and the table's taking of that submit, or a read holds no row of the endpoint, the session was not read, and [`put_again`] decides on a further put.
    fn of(published: &Completion, ahead: &[Seen], behind: &[Seen]) -> Self {
        let endpoint = published.endpoint();
        let row = |rows: &[Seen]| rows.get(endpoint? as usize).copied();
        let active = match (row(ahead), row(behind)) {
            (Some(ahead), Some(behind)) if ahead == behind => behind.1,
            _ => None,
        };
        let session = active.map(|active| {
            let tenure = (active.tenure.generation.get(), active.tenure.epoch.get());
            (u128::from_be_bytes(active.owner_nonce), tenure)
        });
        Self { endpoint, session }
    }

    /// The endpoint, the nonce and the tenure, where each was read.
    fn whole(self) -> Option<(u32, u128, (u64, u32))> {
        let (nonce, tenure) = self.session?;
        Some((self.endpoint?, nonce, tenure))
    }

    /// Whether `later`, the owner of the put behind this one's, shows an owner change: two endpoints that were both read and differ, whatever was read of their sessions, or two owners read whole that differ in owner boot nonce or tenure. A session that was not read shows no change at one endpoint.
    fn changed(self, later: Self) -> bool {
        let moved = self.endpoint.zip(later.endpoint);
        let whole = self.whole().zip(later.whole());
        moved.is_some_and(|(was, now)| was != now) || whole.is_some_and(|(was, now)| was != now)
    }

    /// `<endpoint>:<nonce>:<generation>.<epoch>`, the nonce as 32 lowercase hexadecimal digits, with `-` for the endpoint, and for the nonce and the tenure, where they were not read.
    fn text(self) -> String {
        let endpoint = (self.endpoint).map_or("-".to_owned(), |endpoint| endpoint.to_string());
        match self.session {
            Some((nonce, (generation, epoch))) => {
                format!("{endpoint}:{nonce:032x}:{generation}.{epoch}")
            }
            None => format!("{endpoint}:-:-"),
        }
    }

    /// The owner `text` states, in the form [`text`](Self::text) writes; `None` for any other text, and for an owner that no start states. [`of`](Self::of) states the endpoint that decided a put, an index that a driver can hold, and a session of such an endpoint alone, from its row: a session that a READY activated, whose owner boot nonce is not zero, which a HELLO's alone is, and whose tenure is that of a session an owner activates ([`Session::is_activated`](crate::storage::Session::is_activated)): a shard generation below 2^32 - 1, which [`Session::activate`](crate::storage::Session::activate) refuses, and an epoch that an attempt activated.
    fn read(text: &str) -> Option<Self> {
        use crate::net::MAX_PEERS;
        use crate::net::ownership::{ActivatedEpoch, ShardGeneration, session_of};
        use crate::storage::Session;
        let mut values = text.split(':');
        let (endpoint, nonce, tenure) = (values.next()?, values.next()?, values.next()?);
        if values.next().is_some() {
            return None;
        }
        let endpoint = match endpoint {
            "-" => None,
            endpoint => {
                let held = |endpoint: &u32| (*endpoint as usize) < MAX_PEERS;
                Some(number(endpoint).filter(held)?)
            }
        };
        let session = match (nonce, tenure) {
            ("-", "-") => None,
            (nonce, tenure) => {
                let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
                let digits = nonce.len() == 32 && nonce.bytes().all(digit);
                let nonce = digits.then(|| u128::from_str_radix(nonce, 16).ok())??;
                let (generation, epoch) = tenure.split_once('.')?;
                let generation = ShardGeneration::new(number(generation)?)?;
                let epoch = ActivatedEpoch::new(number(epoch)?)?;
                let session = session_of(generation.get() as u32, epoch.get());
                if endpoint.is_none() || !Session::is_activated(session) || nonce == 0 {
                    return None;
                }
                Some((nonce, (generation.get(), epoch.get())))
            }
        };
        Some(Self { endpoint, session })
    }
}

/// What a served start keeps of the steps it answered: each step's fact as its last run left it, a cycle's puts in one fact, and the objects those puts published, in their order. The puts' fact stands below the frame's length and one put's entry, and the published objects number no more than that fact names: ONE LINE EACH WAY refuses a put behind that length. A replace is an entry of that one fact, behind the put it names, so the same length refuses the words `replace` and `purge-replace`, and the keys a start replaced number no more than the objects it published. Beside them it keeps what an owner change is read from: the last two puts it published, each with the owner that published it, which its status states as the pair `session`; the first of its published objects that was put from the latest change it saw on; and the instant it took the `put` word that met that change, from which the next `get` step states the time to its first hit as the pair `first_hit_us`.
#[derive(Default)]
pub(crate) struct Service {
    facts: BTreeMap<&'static str, String>,
    published: Vec<Object>,
    /// The keys a `replace` or a `purge-replace` of this service put at the later version, each once.
    replaced: Vec<Replaced>,
    /// The last two published puts, the later one last.
    last: Vec<(Object, Publisher)>,
    /// The place in `published` of the first object put from the latest owner change the service saw on: `None` while it saw no change.
    changed: Option<usize>,
    /// The instant, on the runtime's clock, at which the service took the `put` word that met an owner change; the next `get` step takes it, and the next `put` clears it.
    met_us: Option<u64>,
}

/// A key that a `replace` or a `purge-replace` put at the later version: its object, whether the word invalidated the key's first version ahead of that put, and the count of the puts the start had published by then, which says on which side of an owner change the replace stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Replaced {
    object: Object,
    purged: bool,
    puts: usize,
}

/// What the service does with a request: a reply at once, or the stop, with the loaded requests whose reply stands behind it.
pub(crate) enum Answer {
    Reply(String),
    Stop(Loaded),
}

impl Service {
    /// Records the puts of `fact` and returns whether their step passes, which it does where each ended `Published`, and the pairs of its reply.
    fn wrote(&mut self, fact: &'static str, puts: &[(Object, Ended)]) -> (bool, Record) {
        let named =
            |(object, ended): &(Object, Ended)| format!("{}:{}", object.name(), outcome(ended));
        let text = joined(puts.iter().map(named));
        let us = joined(puts.iter().map(|(_, ended)| took(ended).to_string()));
        let passed = puts.iter().all(|(_, ended)| is(ended, Outcome::Published));
        let kept = self.facts.entry(fact).or_default();
        // A cycle's puts stand in one fact, in their order; a fill stands as its last run left it.
        if fact == "put" && !kept.is_empty() {
            kept.push(',');
            kept.push_str(&text);
        } else {
            kept.clone_from(&text);
        }
        (passed, Record::default().with(fact, text).with("us", us))
    }

    /// Keeps `object`, which a put of this service published at `publisher`, the put's word taken at `took_us`: the object joins the published ones and the last two puts the status states, and where `publisher` shows an owner change against the one that published the put before it ([`Publisher::changed`]), this object is the first put from an owner change on and the time to the first hit counts from `took_us`. A restart whose session was not read stays unseen: its endpoint does not differ, and the put behind such a put shows no change at that endpoint either. The word `put` hands on a put with no session read where it ended ahead of an attempt that published with one session at both of its reads: at a stop, a containment, a submit that the table refused for another cause than `Busy`, or its step's limit ([`put_again`]).
    fn kept(&mut self, object: Object, publisher: Publisher, took_us: u64) {
        let before = self.last.last().map(|(_, before)| *before);
        if before.is_some_and(|before| before.changed(publisher)) {
            self.changed = Some(self.published.len());
            self.met_us = Some(took_us);
        }
        self.published.push(object);
        if self.last.len() == 2 {
            self.last.remove(0);
        }
        self.last.push((object, publisher));
        let stated = |(object, publisher): &(Object, Publisher)| {
            format!("{}:{}", object.name(), publisher.text())
        };
        (self.facts).insert("session", joined(self.last.iter().map(stated)));
    }

    /// The words `replace` and `purge-replace`: puts the later bytes of `object` under its key at [`LATER`], through the loop of the word `put` ([`put_again`]); under `purge` it first invalidates the key's version [`VERSION`], through [`settled`], and puts only behind `Acknowledged`. The word names an object that a `put` of this service published and that it has not replaced: for any other it sends no request and keeps nothing, and its reply's code is `check:object`. ONE LINE EACH WAY: behind a puts' fact of the frame's length it sends none either.
    ///
    /// The step passes where the purge, if one was asked, ended `Acknowledged` and the put ended `Published` at the owner of the put ahead of it. Its code names the first of these that does not hold: `purge`, `replace`, or `owner` for a put that another owner published than the start's last `put` ([`Publisher::changed`]). The word belongs ahead of an owner change: it feeds neither the pair `session` nor the time to the first hit, so the reading of a change stays with the word `put`, and a start that met one here would see none. Only a step that passed replaces the key in the start's books; behind every other the key stands as its put left it.
    ///
    /// The reply's pair is the word's own: the object's name, the purge's ending where one was asked, and the put's, `-` for a put that was not sent and `OwnerChanged` for one that ended `Published` at another owner. The puts' fact takes the same entry with the word behind the name, so a status states each write in its order. `us` holds the time of each request, and `attempts` and `refused` are the put's, as the word `put` states them.
    fn replace(&mut self, handle: &Handle, object: Object, purge: bool, limit: Duration) -> String {
        if (self.facts.get("put")).is_some_and(|kept| kept.len() >= FRAME) {
            return reply(false, "frame", Record::default());
        }
        if !self.published.contains(&object) || replace_of(&self.replaced, &object).is_some() {
            return reply(false, "object", Record::default());
        }
        let word = if purge { "purge-replace" } else { "replace" };
        let deadline_us = deadline(handle, limit);
        let (mut endings, mut us) = (Vec::new(), Vec::new());
        let mut failed = None;
        if purge {
            let key = object.key();
            let invalidate =
                || handle.invalidate(key, VERSION, VERSION, handle.now_us(), deadline_us);
            let purged = settled(handle, deadline_us, invalidate);
            endings.push(outcome(&purged));
            us.push(took(&purged).to_string());
            if !is(&purged, Outcome::Acknowledged) {
                failed = Some("purge");
            }
        }
        let (mut attempts, mut refused) = (0, None);
        if failed.is_none() {
            let (ended, publisher, made, status) =
                put_again(handle, object, Take::Later, deadline_us);
            (attempts, refused) = (made, status);
            let before = self.last.last().map(|(_, before)| *before);
            let changed = publisher.zip(before);
            let changed = changed.is_some_and(|(publisher, before)| before.changed(publisher));
            endings.push(if changed {
                "OwnerChanged".to_owned()
            } else {
                outcome(&ended)
            });
            us.push(took(&ended).to_string());
            failed = match publisher {
                None => Some("replace"),
                Some(_) if changed => Some("owner"),
                Some(_) => None,
            };
        } else {
            endings.push("-".to_owned());
        }
        if failed.is_none() {
            self.replaced.push(Replaced {
                object,
                purged: purge,
                puts: self.published.len(),
            });
        }
        let (name, endings) = (object.name(), endings.join(":"));
        // The object was published by a `put`, so the puts' fact holds an entry ahead of this one.
        let kept = self.facts.entry("put").or_default();
        kept.push_str(&format!(",{name}:{word}:{endings}"));
        let pairs = Record::default()
            .with(word, format_args!("{name}:{endings}"))
            .with("us", us.join(","))
            .with("attempts", attempts);
        let pairs = match refused {
            Some(status) => pairs.with("refused", status),
            None => pairs,
        };
        reply(failed.is_none(), failed.unwrap_or_default(), pairs)
    }

    /// Runs the step `ask` through `handle` and returns its reply, or the loaded requests of a stop. WHAT A STEP PASSES ON states which endings pass. A CONTAINED RUNTIME ANSWERS ONE ERROR: where the runtime reads contained behind the step, `status` among the steps, the reply is the failed one whose code is `check:contained` and nothing else.
    pub(crate) fn answer(&mut self, ask: Ask, handle: &Handle) -> Answer {
        match self.stepped(ask, handle) {
            Answer::Reply(_) if handle.contained() => Answer::Reply(contained()),
            answer => answer,
        }
    }

    /// The step `ask` through `handle`, as [`answer`](Self::answer) runs it.
    fn stepped(&mut self, ask: Ask, handle: &Handle) -> Answer {
        Answer::Reply(match ask {
            Ask::Fill { seed, limit } => {
                let deadline_us = deadline(handle, limit);
                let put = |object| {
                    (
                        object,
                        settled(handle, deadline_us, || {
                            lend_put(handle, object, Take::First, deadline_us)
                        }),
                    )
                };
                let (passed, pairs) = self.wrote("fill", &Object::fill(seed).map(put));
                reply(passed, "fill", pairs)
            }
            Ask::Put {
                seed,
                cycle,
                place,
                limit,
            } => {
                // ONE LINE EACH WAY: the kept puts alone fill a frame, so no status reads from here on, and a further put would only grow what the start keeps.
                if (self.facts.get("put")).is_some_and(|kept| kept.len() >= FRAME) {
                    return Answer::Reply(reply(false, "frame", Record::default()));
                }
                let object = Object::put(seed, cycle, place);
                // A key that a word replaced takes its first bytes no second time: the owner publishes a put whatever version the key's object carries, and a get behind it would read a right owner's answer as an earlier publication.
                if replace_of(&self.replaced, &object).is_some() {
                    return Answer::Reply(reply(false, "object", Record::default()));
                }
                // The word's own instant, read ahead of its first submit: where its put meets an owner change, the time to the first hit counts from here.
                let took_us = handle.now_us();
                let deadline_us = deadline(handle, limit);
                // A first hit is of the `get` behind the put that met a change, and this put is a later one.
                self.facts.remove("first_hit_us");
                self.met_us = None;
                let (ended, publisher, attempts, refused) =
                    put_again(handle, object, Take::First, deadline_us);
                if let Some(publisher) = publisher {
                    self.kept(object, publisher, took_us);
                }
                let (passed, pairs) = self.wrote("put", &[(object, ended)]);
                let pairs = pairs.with("attempts", attempts);
                // The owner's status of the latest attempt that ended `Failed`: the put fact of a put that did not publish names its last attempt's ending alone, and no status.
                let pairs = match refused {
                    Some(status) => pairs.with("refused", status),
                    None => pairs,
                };
                reply(passed, "put", pairs)
            }
            Ask::Replace {
                seed,
                cycle,
                place,
                purge,
                limit,
            } => self.replace(handle, Object::put(seed, cycle, place), purge, limit),
            Ask::Get {
                seed,
                killed,
                limit,
            } => {
                let deadline_us = deadline(handle, limit);
                // The walk copies no object: it takes the fill set and then each place of the published objects that [`walked`] names, a replaced key once.
                let fill = Object::fill(seed);
                let places: Vec<usize> = walked(&self.published, &self.replaced).collect();
                let count = fill.len() + places.len();
                let puts = places.iter().map(|at| (self.published[*at], Some(*at)));
                let objects = fill.iter().map(|object| (*object, None)).chain(puts);
                // A step ends at its deadline: a read at or behind it is not started, and a walk the deadline cut fails the step, whatever the reads it made read.
                let started = |(object, put): (Object, Option<usize>)| {
                    let replace = put.and_then(|_| replace_of(&self.replaced, &object));
                    let take = replace.map_or(Take::First, |_| Take::Later);
                    (handle.now_us() < deadline_us)
                        .then(|| (read(handle, object, take, None, deadline_us), put, replace))
                };
                let reads: Vec<_> = objects.map_while(started).collect();
                let text = joined(reads.iter().map(|(read, ..)| read.fact.clone()));
                let us = joined(reads.iter().map(|(read, ..)| read.us.to_string()));
                self.facts.insert("get", text.clone());
                // The time to the first hit behind an owner change: from the `put` word that met the change to the end of this step's first `Complete` get.
                let hit_us = reads.iter().find_map(|(read, ..)| read.hit_us);
                if let Some((met_us, hit_us)) = self.met_us.take().zip(hit_us) {
                    let first_hit_us = hit_us.saturating_sub(met_us);
                    (self.facts).insert("first_hit_us", first_hit_us.to_string());
                }
                // WHAT A STEP PASSES ON: behind an owner change the fill set may read what a cold owner gives, and so may a published object that [`cold`] names.
                let judged = |(read, put, replace): &(Got, Option<usize>, Option<Replaced>)| {
                    let cold = self.changed.is_some_and(|changed| {
                        put.is_none_or(|put| cold(&self.published, &self.replaced, changed, put))
                    });
                    fault(read.reading, *replace, cold, killed)
                };
                let failed = verdict(reads.len() == count, reads.iter().map(judged));
                let replaced = reads.iter().filter(|(.., replace)| replace.is_some());
                let replaced = counted(replaced.map(|(read, ..)| read.reading));
                self.facts.insert("replaced", replaced.clone());
                let pairs = Record::default().with("get", text).with("us", us);
                reply(
                    failed.is_none(),
                    failed.unwrap_or_default(),
                    pairs.with("replaced", replaced),
                )
            }
            Ask::Miss { seed, limit } => {
                let (absent, deadline_us) = (Object::absent(seed), deadline(handle, limit));
                let get = || handle.get(absent.key(), handle.now_us(), deadline_us);
                let ended = settled(handle, deadline_us, get);
                // The fact names the key that was read, so the check holds a miss to its own seed.
                let text = format!("{}:{}", absent.name(), outcome(&ended));
                self.facts.insert("miss", text.clone());
                let pairs = Record::default()
                    .with("miss", text)
                    .with("us", took(&ended));
                reply(is(&ended, Outcome::Missing), "miss", pairs)
            }
            Ask::Concurrent {
                seed,
                threads,
                gets,
                limit,
            } => self.concurrent(handle, seed, (threads, gets), limit),
            Ask::Status => {
                let status = Record::default();
                let with =
                    |status: Record, (fact, text): (&&str, &String)| status.with(*fact, text);
                self.facts.iter().fold(status, with).line("ok")
            }
            Ask::LoadedStop { seed, gets, limit } => {
                return Answer::Stop(Loaded::begin(handle, seed, gets, limit));
            }
        })
    }

    /// The step `concurrent-gets`: `gets` gets of the fill set of `seed` from `threads` threads, each with a clone of `handle`. Thread `t` makes the gets `t`, `t + threads` and so on below `gets`, and get `g` reads object `g` modulo the fill set. The threads that started meet at one gate ahead of their first gets ([`Meet`]), and the step keeps the most gets that were under way at one time ([`UnderWay`]). The fact holds the two counts, then each distinct reading with the gets that gave it, and then that number as `atonce`; the step passes where every get returned its object's exact bytes and two gets or more were under way at one time, so threads that ran one behind the other pass no step. A worker makes no get at or behind the step's deadline, so a step cut there fails by its count, and the words give no fewer gets than threads, so each thread makes a get.
    fn concurrent(
        &mut self,
        handle: &Handle,
        seed: u32,
        (threads, gets): (u32, u32),
        limit: Duration,
    ) -> String {
        let (deadline_us, began) = (deadline(handle, limit), Instant::now());
        let objects = Object::fill(seed);
        let meet = Meet::default();
        let under_way = UnderWay {
            counts: Mutex::default(),
            #[cfg(test)]
            held: HELD.take(),
        };
        #[cfg(test)]
        let apart = APART.get().then(Mutex::<()>::default);
        let (meet, under_way) = (&meet, &under_way);
        #[cfg(test)]
        let apart = &apart;
        let worker = |thread: u32| {
            let handle = handle.clone();
            move || {
                meet.stand(&handle, deadline_us);
                let (mut exact, mut tally) = (0_u32, BTreeMap::new());
                for get in (thread..gets).step_by(threads as usize) {
                    // A step ends at its deadline: a get behind it is not made, and the step then fails by its count of exact gets.
                    if handle.now_us() >= deadline_us {
                        break;
                    }
                    let object = objects[get as usize % objects.len()];
                    #[cfg(test)]
                    let _one = (apart.as_ref())
                        .map(|one| one.lock().unwrap_or_else(PoisonError::into_inner));
                    let read = read(&handle, object, Take::First, Some(under_way), deadline_us);
                    exact += u32::from(read.reading == Reading::Exact);
                    *tally.entry(read.fact).or_insert(0_u32) += 1;
                }
                (exact, tally)
            }
        };
        let tallies: Vec<(u32, BTreeMap<String, u32>)> = std::thread::scope(|scope| {
            // A worker whose thread the system refuses makes no get, so the step fails by its count; the workers that started are joined ahead of the reply.
            let started = |thread: u32| {
                let builder = std::thread::Builder::new();
                #[cfg(test)]
                let builder = match UNSTARTED.get() {
                    Some(first) if thread >= first => builder.stack_size(1 << 62),
                    _ => builder,
                };
                builder.spawn_scoped(scope, worker(thread)).ok()
            };
            let workers: Vec<_> = (0..threads).map(started).collect();
            // The gate waits for the threads that started, and for no other.
            meet.started(workers.iter().flatten().count() as u32);
            // A thread that did not start, as one that unwound, made no get that counts.
            let ended = |worker: Option<std::thread::ScopedJoinHandle<'_, _>>| {
                worker.and_then(|worker| worker.join().ok())
            };
            (workers.into_iter().map(ended))
                .map(Option::unwrap_or_default)
                .collect()
        });
        let exact: u32 = tallies.iter().map(|(exact, _)| exact).sum();
        let mut readings = BTreeMap::new();
        for (fact, count) in tallies.iter().flat_map(|(_, tally)| tally) {
            *readings.entry(fact.as_str()).or_insert(0_u32) += count;
        }
        let counted = |(fact, count): (&&str, &u32)| format!("{fact}:{count}");
        let most = under_way.most();
        let readings = joined(readings.iter().map(counted));
        let text = format!("{threads}/{gets};{readings};atonce:{most}");
        self.facts.insert("concurrent", text.clone());
        let us = began.elapsed().as_micros();
        let pairs = Record::default().with("concurrent", text).with("us", us);
        reply(exact == gets && most >= TOGETHER, "concurrent", pairs)
    }
}

/// A loaded stop's requests, for the reply behind the stop: the handle that reads them, how the put ahead of the load ended, as a fact reads it, the load's put's ticket and each get's, or the cause that refused its submit, and whether the engine counted each get's first send ahead of the stop.
pub(crate) struct Loaded {
    handle: Handle,
    prepared: String,
    put: Result<Ticket, Refusal>,
    gets: Vec<Result<Ticket, Refusal>>,
    sent: bool,
}

impl Loaded {
    /// Submits the load through `handle`: the put first, of the fill set's largest object of `seed`, then `gets` gets. It keeps their tickets, waits for no terminal, and returns once the engine counted each get's first send, or at the step's limit: the engine counts a get where the transport took its first frame, and a finished turn publishes the count. A wait that ended at the limit still hands the load on for the stop; the reply then fails by the count that was not reached.
    ///
    /// The gets read the fill set's third object, of 200,000 bytes, which this call publishes ahead of the load and waits for, so a get the stop meets is one whose bytes are still arriving; that put also waits out a start that holds no session yet. The load follows once the table holds no entry of that put, so the engine has retired it and the load's requests find the session's slots free.
    fn begin(handle: &Handle, seed: u32, gets: u32, limit: Duration) -> Self {
        let deadline_us = deadline(handle, limit);
        let [.., read, object] = Object::fill(seed);
        let ended = settled(handle, deadline_us, || {
            lend_put(handle, read, Take::First, deadline_us)
        });
        // The outcome is kept and the completion dropped: a completion in hand keeps its entry, and the count below reads the request's own retirement.
        let prepared = outcome(&ended);
        drop(ended);
        while handle.counters().entries_in_use > 0 && handle.now_us() < deadline_us {
            std::hint::spin_loop();
        }
        Self::load(handle, prepared, (object, read), gets, deadline_us)
    }

    /// The load behind the put that prepared it, which ended as `prepared`: a put of `object` and then `gets` gets of `read`, each until `deadline_us`, and the wait for the count of each get's first send, which ends at that deadline at the latest. The count is read as its difference from the count ahead of the load, against the gets the table took, and whether it was reached is kept here, ahead of the stop: a count read behind the stop would be no witness of a get in flight.
    fn load(
        handle: &Handle,
        prepared: String,
        (object, read): (Object, Object),
        gets: u32,
        deadline_us: u64,
    ) -> Self {
        let sent = || {
            let fetch = handle.counters().fetch;
            fetch.map_or(0, |fetch| fetch.first_sends.iter().sum::<u64>())
        };
        let before = sent();
        let ticket = |submitted: Result<Submitted, Refused>| match submitted {
            Ok(submitted) => Ok(submitted.ticket),
            Err(refused) => Err(refused.cause),
        };
        let put = ticket(lend_put(handle, object, Take::First, deadline_us));
        let get = |_| ticket(handle.get(read.key(), handle.now_us(), deadline_us));
        let gets: Vec<_> = (0..gets).map(get).collect();
        let asked = gets.iter().filter(|get| get.is_ok()).count() as u64;
        let counted = || sent() >= before.saturating_add(asked);
        while !counted() && handle.now_us() < deadline_us {
            std::hint::spin_loop();
        }
        Self {
            handle: handle.clone(),
            prepared,
            put,
            gets,
            sent: counted(),
        }
    }

    /// A LOADED STOP REPLIES BEHIND THE END RECORD: the reply's line, formed behind the stop from each request's completion and from `end`, the start's end record: `ended` is whether the start ended by its rule for 0, which asks the record's publication with a verdict of `ok` and the lift of the start's mark of the boot. It holds how the put ahead of the load ended, the load's put's outcome and each get's, each with whether its admission was published, and the first, second and third count as the record spells them. It passes only where the put ahead of the load was published, the load's put and each get ended `Stopped` with its admission published, the engine counted each get's first send ahead of the stop, the second count is lower than the first, the third stands between the first less the record's own share and the first at each of the first count's page sizes, and the record stands and the start's mark of the boot was lifted; a put the engine never admitted was never in flight, so it passes no more than a get that was not, and a get whose first frame the transport never took met no stop under load. The environment keeps up to its share of pages to the process's exit, so the third count inside that band is no reading of every page as free. The code names the first of these that does not hold, `prepared`, `put`, `get`, `sent`, `held`, `freed` or `end`.
    pub(crate) fn reply(self, end: &Record, ended: bool) -> String {
        // A CONTAINED RUNTIME ANSWERS ONE ERROR: a stop that was contained gave no request the stop's outcome.
        if self.handle.contained() {
            return contained();
        }
        // Behind a proven stop every ticket answers, and a take removes its completion.
        let met = |ticket: &Result<Ticket, Refusal>| {
            let (stopped, admitted, outcome) = match ticket.map(|ticket| self.handle.take(ticket)) {
                Ok(Taken::Done(completion)) => (
                    completion.outcome() == Outcome::Stopped,
                    completion.admitted_us().is_some(),
                    format!("{:?}", completion.outcome()),
                ),
                Ok(Taken::Pending) => (false, false, "Pending".to_owned()),
                Ok(Taken::Gone) => (false, false, "Gone".to_owned()),
                Err(cause) => (false, false, format!("Refused{cause:?}")),
            };
            let admission = if admitted { "admitted" } else { "unadmitted" };
            Met {
                stopped,
                admitted,
                fact: format!("{outcome}:{admission}"),
            }
        };
        let put = met(&self.put);
        let gets: Vec<_> = self.gets.iter().map(met).collect();
        graded(&self.prepared, &put, &gets, self.sent, end, ended)
    }
}

/// How one request of a load read behind the stop: whether it ended `Stopped`, whether its admission was published, and its fact, the outcome's name with `admitted` or `unadmitted`.
struct Met {
    stopped: bool,
    admitted: bool,
    fact: String,
}

/// The loaded stop's reply over what its requests read: `prepared`, how the put ahead of the load ended, the load's `put` and its `gets`, `sent`, whether the engine counted each get's first send ahead of the stop, and `end` and `ended` as [`Loaded::reply`] takes them, by that function's rule.
fn graded(
    prepared: &str,
    put: &Met,
    gets: &[Met],
    sent: bool,
    end: &Record,
    ended: bool,
) -> String {
    let count = |key: &str| {
        let named = end.0.iter().find(|(name, _)| name == key);
        named.map_or("unread", |(_, count)| count.as_str())
    };
    let (first, second, third) = (count("first"), count("second"), count("third"));
    let read = |count: &str| count_of(count).flatten();
    let held =
        (read(second).zip(read(first))).is_some_and(|(second, first)| lower(&second, &first));
    // The environment keeps up to its share of pages until its process exits, so the third count, read in the process behind the release, stands between the first less that share and the first at each page size. The share is the end record's own. A share or a third that is no count of exactly the first's page sizes fails the grade, as a share above the first does: none is taken as zero.
    let level = (read(first).zip(read(count("share"))))
        .and_then(|(first, share)| less(&first, &share).map(|level| (first, level)));
    let freed = level
        .zip(read(third))
        .is_some_and(|((first, level), third)| {
            third.keys().eq(first.keys()) && !above(&third, &first) && !above(&level, &third)
        });
    let holds = [
        ("prepared", prepared == "Published"),
        ("put", put.stopped && put.admitted),
        ("get", gets.iter().all(|get| get.stopped && get.admitted)),
        ("sent", sent),
        ("held", held),
        ("freed", freed),
        ("end", ended),
    ];
    let failed = holds.into_iter().find(|(_, holds)| !holds);
    let pairs = Record::default()
        .with("prepared", prepared)
        .with("put", &put.fact)
        .with("gets", joined(gets.iter().map(|get| get.fact.clone())))
        .with("first", first)
        .with("second", second)
        .with("third", third);
    reply(failed.is_none(), failed.map_or("", |(fact, _)| fact), pairs)
}

/// Binds the socket of the held state directory `state`, for its owner's use alone, and makes its accepts return at once. The socket is bound inside [`STAGING`], a directory of mode 0700 that this call makes there, takes its mode of 0600 and is then linked at [`SOCKET`], so under no creation mask does it stand where another user could connect to it, and it takes no place an entry holds. Every path runs through the held directory, so the bind follows no second resolution of the directory's path and a path of any length binds. The start removed an earlier start's socket with its records, and what an earlier start left of its staging directory ([`unstaged`]); this call makes its staging directory where no entry stands at that name and removes nothing but that directory and the one name it bound there.
///
/// # Errors
///
/// The error of the staging directory's creation, as for an entry that stands at its name, of the bind, of the mode or of the link, as for a socket that stands there already.
pub(crate) fn listening(state: &HeldDirectory) -> std::io::Result<UnixListener> {
    let held = state.anchored();
    let (staging, socket) = (held.join(STAGING), held.join(SOCKET));
    let bound = staging.join(SOCKET);
    std::fs::DirBuilder::new().mode(0o700).create(&staging)?;
    let placed = UnixListener::bind(&bound).and_then(|listener| {
        std::fs::set_permissions(&bound, std::fs::Permissions::from_mode(0o600))?;
        std::fs::hard_link(&bound, &socket)?;
        listener.set_nonblocking(true)?;
        Ok(listener)
    });
    let _ = std::fs::remove_file(&bound);
    let _ = std::fs::remove_dir(&staging);
    placed
}

/// Removes what an earlier start left of its staging directory in the state directory `state`: a directory at [`STAGING`] that an owner `trusted` admits owns, that neither its group nor others can write, that stands on the state directory's own mount, and that holds nothing or one socket named [`SOCKET`] that an owner `trusted` admits owns. Any other entry at that name is not a start's: it is read with no link followed, and the start is refused with the entry and what it holds as they stand.
///
/// # Errors
///
/// The refusal of an entry that is no such directory, as a line for the error stream, or the error of the read or the removal.
pub(super) fn unstaged(state: &HeldDirectory, trusted: Trusted) -> Result<(), String> {
    let (name, socket) = (OsStr::new(STAGING), OsStr::new(SOCKET));
    let unread = |error: std::io::Error| format!("the {STAGING} entry: {error}");
    let entry = match state.link_metadata(name) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        found => found.map_err(unread)?,
    };
    let refused =
        || format!("the state directory: its entry {STAGING} is no staging directory a start left");
    if !entry.is_dir() || !owned(&entry, trusted) {
        return Err(refused());
    }
    let staging = state.subdirectory(name).map_err(unread)?;
    // What a start left stands on the state directory's own mount. The descriptor of that comparison goes back ahead of the listing, which opens one of its own.
    let mounted = staging
        .readable()
        .and_then(|listed| state.shares_mount(&listed));
    if !mounted.map_err(unread)? {
        return Err(refused());
    }
    // Its one socket is one that the rule's owner owns.
    let bound = |name: &OsString| {
        let entry = staging.link_metadata(name);
        let left = |entry: Metadata| entry.file_type().is_socket() && trusted.admits(entry.uid());
        name == socket && entry.is_ok_and(left)
    };
    let entries = std::fs::read_dir(staging.anchored()).map_err(unread)?;
    match sole(entries.map(|entry| entry.map(|entry| entry.file_name()))).map_err(unread)? {
        Listed::Empty => {}
        Listed::One(one) if bound(&one) => staging.unlink(socket).map_err(unread)?,
        Listed::One(_) | Listed::More => return Err(refused()),
    }
    std::fs::remove_dir(state.anchored().join(name)).map_err(unread)
}

/// What a directory's listing gave, read no further than its second entry.
#[derive(Debug, PartialEq, Eq)]
enum Listed<N> {
    Empty,
    One(N),
    More,
}

/// Whether `entries` gives no entry, one, or more than one. It asks for a second entry only behind a first and for no third, so its work does not grow with the directory, and an entry that could not be read is its error and no end of the listing.
fn sole<N>(mut entries: impl Iterator<Item = std::io::Result<N>>) -> std::io::Result<Listed<N>> {
    let Some(first) = entries.next().transpose()? else {
        return Ok(Listed::Empty);
    };
    let second = entries.next().transpose()?;
    Ok(second.map_or(Listed::One(first), |_| Listed::More))
}

/// The reads and the writes of one frame on a stream, all inside one bound: each waits for what is left of the bound and fails as timed out once nothing is left. A socket's own timeout bounds one call, so a frame that arrives or leaves in parts, each inside that timeout, would otherwise take any time; a call a signal interrupted comes back here and waits for what is left, not for the whole bound again.
struct Within<'s>(&'s UnixStream, Instant);

impl Within<'_> {
    /// What is left of the bound, which is never zero: a socket refuses a timeout of zero.
    fn remaining(&self) -> std::io::Result<Duration> {
        let left = self.1.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        Ok(left)
    }
}

impl Read for Within<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.0.set_read_timeout(Some(self.remaining()?))?;
        let mut stream = self.0;
        stream.read(buffer)
    }
}

impl Write for Within<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.set_write_timeout(Some(self.remaining()?))?;
        let mut stream = self.0;
        stream.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Writes `line` and its line feed to `stream`, the whole of it within [`TOLD`].
///
/// # Errors
///
/// The error of a timeout the stream refused or of a line it did not take whole in that time.
pub(crate) fn told(stream: &UnixStream, line: &str) -> std::io::Result<()> {
    sent(stream, format!("{line}\n").as_bytes())
}

/// Writes `frame`, a reply's line with its line feed, to `stream`, the whole of it within [`TOLD`]. The write allocates nothing, so a starter that holds a frame's bytes ahead of its stop answers with them behind a containment's notice.
///
/// # Errors
///
/// The error of a timeout the stream refused or of a frame it did not take whole in that time.
pub(crate) fn sent(stream: &UnixStream, frame: &[u8]) -> std::io::Result<()> {
    Within(stream, Instant::now() + TOLD).write_all(frame)
}

/// `line` where it fits one frame with its line feed, else the failed reply whose code is `check:frame`: a reader takes at most [`FRAME`] bytes of a frame, and a longer reply would reach it cut.
fn framed(line: String) -> String {
    if line.len() < FRAME {
        return line;
    }
    reply(false, "frame", Record::default())
}

/// Whether the asker behind `stream` closed its end: one read that does not wait meets the end of the stream. An asker that waits for its reply has sent its whole line and sends nothing more, so the read then finds nothing to take and says so. A stream whose asker closed its sending half alone reads as closed; the program's asker closes no half.
fn left(mut stream: &UnixStream) -> bool {
    let probed = (stream.set_nonblocking(true)).and_then(|()| stream.read(&mut [0]));
    let _ = stream.set_nonblocking(false);
    matches!(probed, Ok(0))
}

/// How a served start's service ended.
pub(crate) enum Served {
    /// The start's stop read true, between two connections or while a frame arrived.
    Stopped,
    /// A loaded stop asked for the stop: its requests, and the connection that awaits their reply.
    Loaded(Loaded, UnixStream),
    /// The listener's accept failed with an error the service does not try again.
    Failed(std::io::Error),
}

/// ONE LINE EACH WAY: answers the requests that reach `listener` through `handle`, one connection at a time on the calling thread. It ends as [`Served::Stopped`] once `stopped` reads true between two connections, and as [`Served::Loaded`] once that word asked for the stop. A step runs to its end ahead of the next read of `stopped`, so a stop waits for the step under way, no longer than that step's limit, and a stop that came while a frame arrived is taken ahead of that frame's step. A connection that sends no whole frame within [`TOLD`] of its accept gets no reply, however its bytes arrive, words the step's reader refuses get the code `check:words`, a step whose asker closed its end ahead of it is not run, and a reply that passes the frame is answered by the code `check:frame`.
///
/// An accept with no connection waiting is tried again behind one turn, and one that a signal cut or whose connection was lost ahead of it is tried again at once, each behind a read of `stopped`. Any other error of the accept ends the service as [`Served::Failed`] with it, at its first occurrence and with no further accept. Such an error may pass, as a shortage of descriptors does once one comes free, but nothing bounds how long it lasts, and a start that went on trying would stay ready while every word times out.
pub(crate) fn served(
    listener: &UnixListener,
    handle: &Handle,
    stopped: impl Fn() -> bool,
) -> Served {
    let accept = || listener.accept().map(|(stream, _)| stream);
    #[cfg(test)]
    let accept = || {
        let given = ACCEPTS.with_borrow_mut(std::collections::VecDeque::pop_front);
        given.unwrap_or_else(accept)
    };
    let mut service = Service::default();
    while !stopped() {
        let stream = match accept() {
            Ok(stream) => stream,
            Err(error) => match error.kind() {
                std::io::ErrorKind::WouldBlock => {
                    std::thread::park_timeout(TURN);
                    continue;
                }
                std::io::ErrorKind::Interrupted | std::io::ErrorKind::ConnectionAborted => continue,
                _ => return Served::Failed(error),
            },
        };
        let mut frame = Vec::new();
        // The frame's bound runs from the accept, over every read of it.
        let within = Within(&stream, Instant::now() + TOLD);
        if !read_frame(&mut BufReader::new(within), &mut frame) {
            continue;
        }
        let line = String::from_utf8(frame).unwrap_or_default();
        // A word that ended for want of its reply has closed its end, and its step is not run behind it.
        if left(&stream) {
            continue;
        }
        // A stop that came while the frame arrived is taken ahead of the frame's step.
        if stopped() {
            break;
        }
        let answer = match Ask::of(line.trim_end_matches('\n')) {
            Ok(ask) => service.answer(ask, handle),
            Err(_) => Answer::Reply(reply(false, "words", Record::default())),
        };
        match answer {
            // A reply its asker did not take is the asker's to miss.
            Answer::Reply(line) => drop(told(&stream, &framed(line))),
            Answer::Stop(loaded) => return Served::Loaded(loaded, stream),
        }
    }
    Served::Stopped
}

/// The entry [`SOCKET`] of the state directory `held`, pinned with no link followed, where it is a socket that an owner `trusted` admits owns and that neither its group nor others can write: the entry a served start of root or of this user binds. A link, an entry of another kind and a socket of another owner are refused here, ahead of any byte sent.
///
/// # Errors
///
/// The error of an entry that cannot be opened, as one that does not stand, or the refusal of an entry that is not such a socket.
fn pinned(held: &HeldDirectory, trusted: Trusted) -> std::io::Result<File> {
    let pinned = held.entry(OsStr::new(SOCKET), libc::O_PATH | libc::O_NOFOLLOW, 0)?;
    let entry = pinned.metadata()?;
    if !entry.file_type().is_socket() || !owned(&entry, trusted) {
        let refusal = "the entry is no socket of root's or of this user's alone";
        return Err(std::io::Error::other(refusal));
    }
    Ok(pinned)
}

/// The handles of the connect threads of [`dialed`], each kept from its thread's start. A later dial joins a handle here once its thread has finished, which waits for that thread's exit alone, and no handle here is dropped: no connect thread is detached while it may be exiting, and none is joined while it stands inside its connect. A process that exits with the handle of an ended connect thread still here has detached nothing and joined nothing inside a connect: that is the state this list keeps, though a thread sanitizer names such a thread leaked.
static CONNECTS: Kept<()> = Kept::new();

/// A connection to the socket `pinned` holds, through that descriptor, made by `until`: the socket reached is the entry that was read, whatever stands at its name by then. A stream socket's connect has no bound of its own and waits where the listener's queue is full, so it runs on a thread of its own, which holds the pin for it, and this call waits for what is left of the bound. A connect that comes behind the bound is left to its thread, which drops the pin and what the connect gave where this call's end of the channel is gone. The thread's handle goes to [`CONNECTS`] at the thread's start and is never dropped: the thread is left running where it has not returned by the bound, and is not joined while it runs.
///
/// # Errors
///
/// The connect's error, the error of a thread the system refused, or a timeout where the bound passed first.
fn dialed(pinned: File, until: Instant) -> std::io::Result<UnixStream> {
    let through = Path::new("/proc/thread-self/fd").join(pinned.as_raw_fd().to_string());
    let (made, awaited) = std::sync::mpsc::channel();
    let connect = move || {
        let connected = UnixStream::connect(through);
        drop(pinned);
        let _ = made.send(connected);
    };
    // The connect threads of earlier dials that have finished are joined: each join waits for its thread's exit alone.
    CONNECTS.join_finished(forget_payload);
    // A thread the system refuses fails the word, with a line that names the thread.
    let unstarted = |error| std::io::Error::other(format!("the connect's thread: {error}"));
    let connecting = std::thread::Builder::new()
        .spawn(connect)
        .map_err(unstarted)?;
    // The handle is kept from the thread's start, whatever the thread has done by now.
    CONNECTS.keep([connecting]);
    let left = until.saturating_duration_since(Instant::now());
    let timed_out = |_| Err(std::io::ErrorKind::TimedOut.into());
    awaited.recv_timeout(left).unwrap_or_else(timed_out)
}

/// The asking side of ONE LINE EACH WAY: sends `line` to the service that listens in the state directory `state` and returns its reply's line. The entry `requests` is read through the directory as this call holds it and is held to the rule of owner `trusted`, which admitted the directory, and the connect runs through the entry as it was read, so a path of any length reaches its socket and a link or another user's socket reaches nothing. The whole exchange has one bound, `wait` from this call: the connect, the request's line and the reply each take what is left of it, so a service that accepts nothing, takes no line or sends no whole reply ends the call as timed out. A connect that comes behind the bound is dropped unused and writes nothing to the entry.
///
/// # Errors
///
/// Why no reply was read, as a line for the error stream: no service listens, the entry is none a served start binds, the request did not go out, or no whole frame came back in time.
pub(crate) fn asked(
    held: &HeldDirectory,
    state: &Path,
    trusted: Trusted,
    line: &str,
    wait: Duration,
) -> Result<String, String> {
    let socket = state.join(SOCKET);
    let unreached = |error: std::io::Error| format!("{socket:?}: {error}");
    let until = Instant::now() + wait;
    let pinned = pinned(held, trusted).map_err(unreached)?;
    let stream = dialed(pinned, until).map_err(unreached)?;
    let line = format!("{line}\n");
    let sent = Within(&stream, until).write_all(line.as_bytes());
    sent.map_err(|error| format!("the request: {error}"))?;
    let mut frame = Vec::new();
    let within = Within(&stream, until);
    if !read_frame(&mut BufReader::new(within), &mut frame) {
        return Err("the service sent no whole reply in time".to_owned());
    }
    frame.pop();
    String::from_utf8(frame).map_err(|_| "the reply is no text".to_owned())
}

/// The pairs of `reply`, a reply's line, where its first word is `ok`, whole: `ok` alone or `ok` ahead of a space. A longer word, as `okay`, is no `ok`.
pub(crate) fn passed(reply: &str) -> Option<&str> {
    let pairs = reply.strip_prefix("ok")?;
    (pairs.is_empty() || pairs.starts_with(' ')).then_some(pairs)
}

/// The arm of `check requests`, which its word `--arm` names: the owner change the checked run went through. A check that names no arm is a control's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arm {
    /// No owner change.
    Control,
    /// The owner was started again at its endpoint: another owner boot nonce there.
    Restart,
    /// A standby took the shard over: another endpoint.
    Takeover,
}

impl Arm {
    /// The arm `word` names; `None` for a word that names none.
    pub(super) fn of(word: &str) -> Option<Self> {
        Some(match word {
            "control" => Self::Control,
            "restart" => Self::Restart,
            "takeover" => Self::Takeover,
            _ => return None,
        })
    }
}

/// The pairs of `status`, a served start's reply to `status`, by their key; `None` for a status the check does not read: no reply, one whose first word is no `ok`, whole, one that holds a word that is no pair, a pair with no key or a key given twice, and one whose `first_hit_us` is no number.
fn facts(status: Option<&str>) -> Option<BTreeMap<&str, &str>> {
    let mut facts = BTreeMap::new();
    // The pairs stand behind `ok`, each behind one space.
    for pair in status.and_then(passed)?.split(' ').skip(1) {
        let (key, value) = pair.split_once('=')?;
        if key.is_empty() || facts.insert(key, value).is_some() {
            return None;
        }
    }
    let first_hit = facts.get("first_hit_us");
    first_hit
        .is_none_or(|us| number::<u64>(us).is_some())
        .then_some(facts)
}

/// The fact of a get of `object` that returned its bytes, formed from the object alone: its name, `Complete` and the digest of its bytes.
fn complete(object: &Object) -> String {
    let read = digest(METADATA, &object.bytes());
    format!("{}:Complete:{read}", object.name())
}

/// Whether `read`, a get's fact, is of a get of `object` that returned no object and ended as `outcome`.
fn empty(read: &str, object: &Object, outcome: Outcome) -> bool {
    read == format!("{}:{outcome:?}:-", object.name())
}

/// What `read`, a get's fact, says of `object`, a key that was not replaced: the object's bytes for the fact this call forms of them ([`complete`]), `Missing` for a get that ended so with no object, and anything else for every other fact.
fn once(read: &str, object: &Object) -> Reading {
    if read == complete(object) {
        Reading::Exact
    } else if empty(read, object, Outcome::Missing) {
        Reading::Missing
    } else {
        Reading::Other
    }
}

/// What `read`, a get's fact, says of `object`, a replaced key: the later bytes, the first ones or `Missing`, each for the one fact this call forms of it, which ends in the reading's name; anything else for every other fact, a reading with no name or another's among them.
fn twice(read: &str, object: &Object) -> Reading {
    let name = object.name();
    let later = digest(METADATA, &object.later());
    if read == format!("{name}:Complete:{later}:later") {
        Reading::Exact
    } else if read == format!("{}:earlier", complete(object)) {
        Reading::Earlier
    } else if read == format!("{name}:Missing:-:missing") {
        Reading::Missing
    } else {
        Reading::Other
    }
}

/// Whether a get of `puts[at]` may end `Missing` behind an owner change: the object was put ahead of `changed`, the first of `puts` that was put from the change on, and at no place from there on. A cold owner misses what an earlier tenure held alone: an object put again from the change on is one it holds, so its get returns the bytes at each place the object stands.
fn spared(puts: &[Object], changed: usize, at: usize) -> bool {
    at < changed && !puts[changed..].contains(&puts[at])
}

/// The replace of `object` among `replaced`, where the key was replaced.
fn replace_of(replaced: &[Replaced], object: &Object) -> Option<Replaced> {
    let of = |replace: &&Replaced| replace.object == *object;
    replaced.iter().find(of).copied()
}

/// The places of `puts` that a walk of gets reads, in their order: each place but a later place of an object of `replaced`. A replaced key stands once in the walk, at the place of its first put, since one reading says what came back under it.
fn walked<'p>(puts: &'p [Object], replaced: &'p [Replaced]) -> impl Iterator<Item = usize> + 'p {
    let first = |at: &usize| !puts[..*at].contains(&puts[*at]);
    (0..puts.len()).filter(move |at| replace_of(replaced, &puts[*at]).is_none() || first(at))
}

/// Whether a get of `puts[at]` may read what a cold owner gives behind an owner change at `changed`, the first of `puts` that was put from the change on: [`spared`] names the place, and a replace of its key stood ahead of the change as well. A key that was put at the later version from the change on is one the owner behind the change published, so its get returns those bytes.
fn cold(puts: &[Object], replaced: &[Replaced], changed: usize, at: usize) -> bool {
    let ahead = |replace: Replaced| replace.puts <= changed;
    spared(puts, changed, at) && replace_of(replaced, &puts[at]).is_none_or(ahead)
}

/// WHAT A STEP PASSES ON, for one place of a walk of gets: the fact that `reading` does not hold, or `None` where it passes. `replace` is the replace of the place's key, where it was replaced; `cold` says that the place may read what a cold owner gives, behind an owner change; and `killed` is the word that the earlier owner was killed.
///
/// The bytes the start holds last pass. `Missing` passes at a cold place alone. The first bytes of a replaced key never pass behind a purge: an acknowledged invalidate ends the service of the version it names, also behind a restart and a takeover, so the fact is `purged` under every word. Behind a replace with no purge they are `earlier`, unless the place is cold and the earlier owner was killed: recovery may then retain an earlier publication of a key that was not written since. Every other reading is the fact `get`, as for a key that was not replaced.
fn fault(
    reading: Reading,
    replace: Option<Replaced>,
    cold: bool,
    killed: bool,
) -> Option<&'static str> {
    match (reading, replace) {
        (Reading::Exact, _) => None,
        (Reading::Missing, _) if cold => None,
        (Reading::Earlier, Some(replace)) if replace.purged => Some("purged"),
        (Reading::Earlier, Some(_)) if cold && killed => None,
        (Reading::Earlier, Some(_)) => Some("earlier"),
        _ => Some("get"),
    }
}

/// The fact a walk of gets fails by, over the fault of each of its readings ([`fault`]): the first of `get`, `purged` and `earlier` that one of them names, and `get` for a walk that is not `whole`; `None` where the walk passes.
fn verdict(
    whole: bool,
    faults: impl Iterator<Item = Option<&'static str>>,
) -> Option<&'static str> {
    let faults: Vec<&str> = faults.flatten().collect();
    let failed = |fact: &&str| (*fact == "get" && !whole) || faults.contains(fact);
    ["get", "purged", "earlier"].into_iter().find(failed)
}

/// The fact `replaced` over `readings`, the readings of a walk's replaced keys: how many returned the later bytes, how many the earlier ones and how many ended `Missing`, as `later:<n>,earlier:<n>,missing:<n>`. A walk of no replaced key states three zeroes.
fn counted(readings: impl Iterator<Item = Reading>) -> String {
    let (mut later, mut earlier, mut missing) = (0_usize, 0_usize, 0_usize);
    for reading in readings {
        match reading {
            Reading::Exact => later += 1,
            Reading::Earlier => earlier += 1,
            Reading::Missing => missing += 1,
            Reading::Other => {}
        }
    }
    format!("later:{later},earlier:{earlier},missing:{missing}")
}

/// What the fact `put` of a status names, where each of its entries is a write that passed: the objects its puts published, in their order, and the keys its replaces put at the later version. An entry is `<name>:Published` for a put, `<name>:replace:Published` for a replace and `<name>:purge-replace:Acknowledged:Published` for one behind a purge, each of an object of `generation` that a `put` publishes, a replace names an object that an entry ahead of it put and none replaced, and no put names an object that an entry ahead of it replaced. `None` for a fact that holds any other entry.
fn written(fact: &str, generation: u32) -> Option<(Vec<Object>, Vec<Replaced>)> {
    let (mut puts, mut replaced) = (Vec::new(), Vec::new());
    for entry in fact.split(',') {
        let mut parts = entry.split(':');
        let object = Object::named(parts.next()?)?;
        if object.number < PUT_FIRST || object.generation != generation {
            return None;
        }
        let purged = match parts.collect::<Vec<_>>()[..] {
            ["Published"] => {
                // A start puts no first bytes behind a replace of their key.
                if replace_of(&replaced, &object).is_some() {
                    return None;
                }
                puts.push(object);
                continue;
            }
            ["replace", "Published"] => false,
            ["purge-replace", "Acknowledged", "Published"] => true,
            _ => return None,
        };
        if !puts.contains(&object) || replace_of(&replaced, &object).is_some() {
            return None;
        }
        replaced.push(Replaced {
            object,
            purged,
            puts: puts.len(),
        });
    }
    Some((puts, replaced))
}

/// Whether the pair `session` holds under `arm` over a status whose put fact names `puts`, and whether its two tenures do. The pair names the last two puts a start published, the later one last, each with the owner that published it ([`Publisher::text`]).
///
/// A control holds a status that states no owner, one that states one put's, and one whose two owners show no change: two endpoints that were both read and differ are an owner change, whatever was read of their sessions, and so are two owners read whole that differ in owner boot nonce or tenure, and a run that met one is no control. An event arm holds only a pair that names the last two puts of `puts`, in their order, each with its owner read whole: under `restart` the same endpoint under another owner boot nonce, under `takeover` another endpoint, and under both the later tenure above the earlier one, generation first and then epoch. A pair of another form holds under no arm. Each arm compares the last two puts alone: a check belongs directly behind the put that stands behind an owner change, and a control that holds says nothing of a change ahead of the put before the last.
fn owners(session: Option<&str>, puts: &[Object], arm: Arm) -> (bool, bool) {
    // What a status that shows no owner change holds: a control, and no event arm.
    let control = (arm == Arm::Control, true);
    let Some(session) = session else {
        return control;
    };
    fn stated(entry: &str) -> Option<(&str, Publisher)> {
        let (put, owner) = entry.split_once(':')?;
        Some((put, Publisher::read(owner)?))
    }
    let stated: Option<Vec<(&str, Publisher)>> = session.split(',').map(stated).collect();
    let (before, later) = match stated.as_deref() {
        Some([_]) => return control,
        Some([before, later]) => (before, later),
        _ => return (false, true),
    };
    let unchanged = !before.1.changed(later.1);
    let Some((was, now)) = before.1.whole().zip(later.1.whole()) else {
        return (arm == Arm::Control && unchanged, true);
    };
    let named = puts.len() >= 2 && {
        let last = puts[puts.len() - 2..].iter().map(|put| put.name());
        last.eq([before.0, later.0])
    };
    let ((was_endpoint, was_nonce, was_tenure), (endpoint, nonce, tenure)) = (was, now);
    match arm {
        Arm::Control => (unchanged, true),
        Arm::Restart => (
            named && endpoint == was_endpoint && nonce != was_nonce,
            tenure > was_tenure,
        ),
        Arm::Takeover => (named && endpoint != was_endpoint, tenure > was_tenure),
    }
}

/// `check requests`: holds the facts of `status`, a served start's reply to `status`, to the facts this call derives from its own words, and returns the reason code of the first that was not read or does not hold, `check:` with the fact's name, or `None` where all hold. THE SEED GIVES EVERY BYTE: the bytes and the digests of the expected readings are formed here, from `seed` and `cycle` alone. Which puts the start made is the status's own word: the check takes the set of puts from the put fact, holds each to the generation this seed and cycle give, their sum, and asks a read of each.
///
/// The facts in order: `status`, a reply whose first word is `ok` and whose every other word is a pair of a key, not empty, given once, with a `first_hit_us` that is a number where it holds one; `fill`, the fill set's four puts, each `Published`; `put`, one put or more, each `Published` and each of an object of the generation this seed and cycle give, so a put of another seed and cycle with the same sum reads as one of these, and behind a put each replace of its key that passed ([`written`]); `session` and `tenure`, the owners of the start's last two puts as `arm` asks them ([`owners`]); `get`, the fill set and each of those objects, each `Complete` with the digest of its bytes; `replaced`, the status's count of what its gets returned of the replaced keys; `purged` and `earlier`, no replaced key that returned its first bytes where they may not come back; `miss`, the seed's absent key by its name with `Missing`; `concurrent`, `gets` gets from `threads` threads, each `Complete` with its object's digest, and behind them, as `atonce`, the most gets that were under way at one time, from 2 to the threads.
///
/// An event arm, `restart` or `takeover`, asks two puts or more of the put fact, the put behind the change beside the one ahead of it, and asks of the gets what a cold owner gives: the last put's object `Complete` with its digest at each place it stands, and each other object so or `Missing` with no object. So `None` under an event arm says that the start's last put was published by the owner the arm names, under a tenure above that of the put before it, and that a get returned that put's bytes.
///
/// A key that the put fact names as replaced ([`written`]) stands once among the gets ([`walked`]), and its reading is held to the three this call forms from the seed, each ending in its name: `Complete` with the digest of the later bytes and `:later`, `Complete` with the digest of the first bytes and `:earlier`, and `Missing` with `:missing`. Each is judged as the step `get` judges it ([`fault`]): under an event arm the last put stands behind the change, and `killed`, the word that the earlier owner was killed, says something under such an arm alone. The fact `replaced` is the status's own count of the three names, held to the count this call makes of the status's get fact; `purged` and `earlier` are the facts of a replaced key that read its first bytes.
pub(crate) fn check(
    status: Option<&str>,
    seed: u32,
    cycle: u32,
    (threads, gets): (u32, u32),
    arm: Arm,
    killed: bool,
) -> Option<&'static str> {
    let Some(facts) = facts(status) else {
        return Some("check:status");
    };
    let fill = Object::fill(seed);
    let filled: Vec<String> = fill.iter().map(complete).collect();
    let published = |object: &Object| format!("{}:Published", object.name());
    let written = (facts.get("put")).and_then(|puts| written(puts, seed.wrapping_add(cycle)));
    // An event arm reads the put behind the change beside the one ahead of it.
    let written = written.filter(|(puts, _)| arm == Arm::Control || puts.len() >= 2);
    let (session, tenure) = written.as_ref().map_or((true, true), |(puts, _)| {
        owners(facts.get("session").copied(), puts, arm)
    });
    // Each place of the walk with its reading, the replace of its key and whether it may read what a cold owner gives; `None` for gets that are not the walk's count.
    let readings: Option<Vec<(Reading, Option<Replaced>, bool)>> =
        written.as_ref().and_then(|(puts, replaced)| {
            let listed: Vec<&str> =
                (facts.get("get")).map_or(Vec::new(), |get| get.split(',').collect());
            let places: Vec<usize> = walked(puts, replaced).collect();
            // The last put is the one put behind an event arm's change: a cold owner may miss the fill set and each put that [`cold`] names.
            let event = arm != Arm::Control;
            let put = |(at, read): (&usize, &&str)| {
                let (object, replace) = (&puts[*at], replace_of(replaced, &puts[*at]));
                let cold = event && cold(puts, replaced, puts.len() - 1, *at);
                let reading = match replace {
                    Some(_) => twice(read, object),
                    None => once(read, object),
                };
                (reading, replace, cold)
            };
            let whole = listed.len() == fill.len() + places.len();
            let set = fill.iter().zip(&listed);
            let set = set.map(|(object, read)| (once(read, object), None, event));
            whole.then(|| {
                let puts = places.iter().zip(&listed[fill.len()..]);
                set.chain(puts.map(put)).collect()
            })
        });
    let judged = |(reading, replace, cold): &(Reading, Option<Replaced>, bool)| {
        fault(*reading, *replace, *cold, killed)
    };
    let faults: Vec<&str> = readings.as_ref().map_or(Vec::new(), |readings| {
        readings.iter().filter_map(judged).collect()
    });
    let replaced = readings.as_ref().map(|readings| {
        let keys = readings.iter().filter(|(_, replace, _)| replace.is_some());
        counted(keys.map(|(reading, ..)| *reading))
    });
    // Get `g` reads object `g` modulo the fill set, so an object's count is the gets' quotient by the set and one more for a place under the remainder.
    let asked = gets as usize;
    let mut tally = BTreeMap::new();
    for (place, reading) in filled.iter().enumerate() {
        let count = asked / filled.len() + usize::from(place < asked % filled.len());
        if count > 0 {
            *tally.entry(reading.as_str()).or_insert(0_usize) += count;
        }
    }
    let tallied = |(fact, count): (&&str, &usize)| format!("{fact}:{count}");
    let concurrent = format!("{threads}/{gets};{}", joined(tally.iter().map(tallied)));
    // Behind those words the fact states the most gets that were under way at one time: two or more, since the step shows gets under way together, and no more than its threads, since a thread has one get under way.
    let at_once = (facts.get("concurrent"))
        .and_then(|stated| {
            stated
                .strip_prefix(concurrent.as_str())?
                .strip_prefix(";atonce:")
        })
        .and_then(number::<u32>);
    let reads = |fact: &str, expected: &str| facts.get(fact).copied() == Some(expected);
    let holds = [
        (
            "check:fill",
            reads("fill", &joined(fill.iter().map(published))),
        ),
        ("check:put", written.is_some()),
        ("check:session", session),
        ("check:tenure", tenure),
        ("check:get", readings.is_some() && !faults.contains(&"get")),
        (
            "check:replaced",
            replaced.is_some_and(|replaced| reads("replaced", &replaced)),
        ),
        ("check:purged", !faults.contains(&"purged")),
        ("check:earlier", !faults.contains(&"earlier")),
        (
            "check:miss",
            reads("miss", &format!("{}:Missing", Object::absent(seed).name())),
        ),
        (
            "check:concurrent",
            at_once.is_some_and(|most| (TOGETHER..=threads).contains(&most)),
        ),
    ];
    (holds.into_iter().find(|(_, holds)| !holds)).map(|(code, _)| code)
}

/// What the result line of `check requests` states of the owner beside its verdict, read from `status` as [`check`] reads it: `open`, and `first_hit_ms`.
///
/// `open` reads the get fact's first four gets, the fill set of `seed`: `warm` where each returned its object's bytes, `cold` where one or more ended `Missing` and each other returned its bytes, `refused` where each ended `OwnerUnavailable`, and `None` for every other reading and for a status that was not read. `first_hit_ms` is the status's `first_hit_us` in whole milliseconds, rounded up, under an event arm; `None` under a control and for a status that holds no such pair or was not read.
pub(crate) fn opened(
    status: Option<&str>,
    seed: u32,
    arm: Arm,
) -> (Option<&'static str>, Option<u64>) {
    let Some(facts) = facts(status) else {
        return (None, None);
    };
    let fill = Object::fill(seed);
    let listed: Vec<&str> = (facts.get("get")).map_or(Vec::new(), |get| get.split(',').collect());
    let each = |holds: &dyn Fn(&str, &Object) -> bool| {
        listed.len() >= fill.len()
            && (fill.iter().zip(&listed)).all(|(object, read)| holds(read, object))
    };
    let exact = |read: &str, object: &Object| read == complete(object);
    let missed = |read: &str, object: &Object| empty(read, object, Outcome::Missing);
    let open = if each(&exact) {
        Some("warm")
    } else if each(&|read, object| exact(read, object) || missed(read, object)) {
        Some("cold")
    } else if each(&|read, object| empty(read, object, Outcome::OwnerUnavailable)) {
        Some("refused")
    } else {
        None
    };
    let first_hit_us = (facts.get("first_hit_us")).and_then(|us| number::<u64>(us));
    let first_hit_ms = first_hit_us
        .filter(|_| arm != Arm::Control)
        .map(|us| us.div_ceil(1_000));
    (open, first_hit_ms)
}

/// What the result line of `check requests` states of the replaced keys, read from `status` as [`check`] reads it: how many readings of its get fact end in `later`, in `earlier` and in `missing`, the names a get gives to what came back under a replaced key ([`Got`]). A get fact that names none gives three zeroes, so the line of a run that replaced no key says so; `None` for a status that was not read or holds no get fact.
pub(crate) fn returned(status: Option<&str>) -> Option<[usize; 3]> {
    let facts = facts(status)?;
    let get = facts.get("get")?;
    let named = |name: &str| {
        let ends = |read: &&str| read.rsplit(':').next() == Some(name);
        get.split(',').filter(ends).count()
    };
    Some([named("later"), named("earlier"), named("missing")])
}

#[cfg(all(test, not(loom)))]
#[path = "words_tests.rs"]
mod tests;
