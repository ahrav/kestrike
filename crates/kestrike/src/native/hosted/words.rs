//! The request words of the program `kestrike-client`: the channel a served start listens on, the steps it runs through its runtime's public handle, and what a process apart reads of them.
//!
//! Invariants owned by this module:
//!
//! - ONE LINE EACH WAY: a connection to the state directory's socket carries one request frame and one reply frame, in the containment channel's framing and through that channel's one reader, [`read_frame`]. A request's line is the words of its step, as the command line gave them, and the service reads them with the program's own reader of words, so the channel has no grammar of its own. A reply's line is `ok` or `failed` and then `key=value` pairs, as a record's line; a failed reply's first pair is `code`, `check:` with the name of the fact that did not hold. A reply that would pass the frame is answered by a failed one whose code is `check:frame`, and a step whose asker closed its end ahead of it is not run. The frame bounds what a start keeps as well: once the puts it keeps stand at the frame's length, every status reads `check:frame`, and a `put` is then refused ahead of its submit with that code, so neither the kept fact nor the objects it published grow further. A frame has one bound for all its reads or writes: at the service a request's frame from its accept and a reply's line from its first write, and on the asking side one bound for the whole exchange, the connect, the request's line and the reply. A word connects only to an entry it read through the directory it holds, with no link followed, that is a socket of root's or of its own user's and that neither its group nor others can write; and it takes a reply as passed only where its first word is `ok`, whole.
//! - THE WORDS HOLD NO REQUEST LOGIC: every request is a call of the public [`Handle`], and the request driver behind it decides each outcome. A step submits, waits on the ticket and reads the completion. It submits again only what the contract says did not start: a call the table refused `Busy`, and a request that ended `OwnerUnavailable`, of which nothing was sent, each until the step's limit.
//! - WHAT A STEP PASSES ON: a put passes only as `Published`, a get only as `Complete` with the object's exact bytes and metadata length, and a miss only as `Missing`, which the owner decided. Every other ending fails its step: an expiry, a refusal and a failure are no miss.
//! - THE SEED GIVES EVERY BYTE: an object's key and its bytes are the content generator's bytes for the object's number and generation ([`crate::soak::content`]), and the generation is the seed's, for a `put` the seed plus the cycle. A step and `check requests` each derive them from their own words, so the check holds the service's reads to bytes it formed itself. The set of puts a start made is no word of the check: it takes that set from the status and holds each put to the generation its seed and cycle give. The check judges by its own words alone, so a slip in them fails a start whose every step passed: beside the code of a fact that fails it gives what the status reads where that fact first parts from the fact its words give, so its reader has both readings.
//! - A LOADED STOP REPLIES BEHIND THE END RECORD: the word `loaded-stop` publishes one object for its gets to read, then submits its load, one put and then its gets, keeps their tickets, waits for no terminal of the load, and hands the tickets to the start, which stops its runtime by the one stop. The reply goes out once the release ran and the start made its attempt at the end record, with each request's outcome, whether its admission was published, and the three counts the start took; where the engine had not counted each get's first send ahead of the stop, the reply fails with `check:sent`, and where that attempt published no record, or the record's verdict is not `ok`, it fails with `check:end`. Where the port's stop stays unproven the start's supervisor holds the polling thread, the stop does not return and no reply is sent: the asking word's bounded wait ends it nonzero.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::super::containment::{FRAME, read_frame};
use super::{
    Completion, Handle, HeldDirectory, Outcome, Record, Refusal, Refused, Submitted, TOLD, TURN,
    Taken, Ticket, Trusted, Words, above, count_of, less, lower, number, owned,
};

#[cfg(test)]
thread_local! {
    /// The first worker of a threaded step on the calling thread that asks the system for a stack no address space holds, so the system refuses its thread and those of the workers behind it: the cases' control of a worker that does not start.
    pub(super) static UNSTARTED: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// What a case gives the service on the calling thread for its next accepts, in their order and ahead of its listener's own: the seam through which a case makes an accept fail.
    pub(crate) static ACCEPTS: std::cell::RefCell<std::collections::VecDeque<std::io::Result<UnixStream>>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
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
/// The time to live every put asks, in milliseconds, and its cache version: a cycle begins on a wiped store.
const TTL_MS: u32 = 3_600_000;
const VERSION: u64 = 1;
/// How long a step waits ahead of a request it submits again.
const AGAIN: Duration = Duration::from_millis(1);
/// How long a word waits for its reply beyond its step's limit: a loaded stop's reply stands behind the release and the end record.
const BEYOND: Duration = Duration::from_secs(60);
/// The line of a word whose service kept its connection open and sent no whole reply inside the word's bound. ONE LINE EACH WAY serves one connection at a time: a word that comes while another word's step runs waits for that step, and `check requests`, whose bound is two seconds, ends ahead of a step that runs longer.
const UNANSWERED: &str = "the service sent no whole reply in time: it runs one word's step at a time, and a word that comes while a step runs waits for that step's end";
/// The line of a word whose service closed the connection with no whole reply sent, as a service does whose stop came while the word's line arrived. No wait ended that word.
const CLOSED: &str = "the service closed the connection and sent no whole reply";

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
    /// Puts one further object.
    Put {
        seed: u32,
        cycle: u32,
        place: u8,
        limit: Duration,
    },
    /// Reads the fill set and each object a `put` of this service published.
    Get { seed: u32, limit: Duration },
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
            "fill" | "get" | "miss" => &["--seed", "--limit-ms"],
            "put" => &["--seed", "--cycle", "--place", "--limit-ms"],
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
        Ok(match step {
            "fill" => Self::Fill {
                seed: seed()?,
                limit: limit()?,
            },
            "put" => Self::Put {
                seed: seed()?,
                cycle: words.parsed("--cycle", number)?,
                place: words.parsed("--place", |place| {
                    number(place).filter(|place| *place <= PUT_LAST - PUT_FIRST)
                })?,
                limit: limit()?,
            },
            "get" => Self::Get {
                seed: seed()?,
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
            | Self::Miss { limit, .. }
            | Self::Concurrent { limit, .. }
            | Self::LoadedStop { limit, .. } => limit,
            Self::Status => Duration::ZERO,
        };
        limit.saturating_add(BEYOND)
    }
}

/// The threads and the gets of the threaded step, as `--threads` and `--gets` give them to the step and to `check requests` alike: 1 to [`ENTRIES`] threads, and no fewer gets than threads, so each thread makes a get and the count of threads a fact states is the count that read.
///
/// # Errors
///
/// The word that is missing, repeated or outside that range, as a sentence.
pub(super) fn shape(words: &Words) -> Result<(u32, u32), String> {
    let threads = words.parsed("--threads", |threads| {
        number(threads).filter(|threads| (1..=ENTRIES).contains(threads))
    })?;
    let gets = words.parsed("--gets", |gets| {
        number(gets).filter(|gets| *gets >= threads)
    })?;
    Ok((threads, gets))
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
    mut submit: impl FnMut() -> Result<Submitted, Refused>,
) -> Ended {
    loop {
        let ended = match submit() {
            Ok(submitted) => match handle.wait(submitted.ticket) {
                Taken::Done(completion) => Ok(completion),
                // A wait answers no `Pending`, and a ticket this call alone holds names its request.
                Taken::Pending | Taken::Gone => return None,
            },
            Err(refused) => Err(refused.cause),
        };
        let unstarted = match &ended {
            Ok(completion) => completion.outcome() == Outcome::OwnerUnavailable,
            Err(cause) => *cause == Refusal::Busy,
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

/// Lends an entry, writes `object` into it and submits its put.
fn lend_put(handle: &Handle, object: Object, deadline_us: u64) -> Result<Submitted, Refused> {
    let mut lent = handle.lend()?;
    // An object that passes the entry's room is written in no part, and its put is then refused `Invalid` by its lengths' sum.
    let _ = lent.write(&object.bytes());
    let (key, now_us) = (object.key(), handle.now_us());
    lent.put(
        key,
        VERSION,
        METADATA,
        object.body,
        TTL_MS,
        now_us,
        deadline_us,
    )
}

/// A get of `object`: whether it returned the object's exact bytes behind the object's metadata length, its fact, `<name>:<outcome>:<digest>` with `-` for a get that returned no object, and the microseconds it took.
fn read(handle: &Handle, object: Object, deadline_us: u64) -> (bool, String, u64) {
    let get = || handle.get(object.key(), handle.now_us(), deadline_us);
    let ended = settled(handle, deadline_us, get);
    let returned = match &ended {
        Some(Ok(completion)) if completion.outcome() == Outcome::Complete => {
            Some((completion.metadata_len(), completion.bytes()))
        }
        _ => None,
    };
    // The expected bytes are formed only for a get that returned an object.
    let exact = returned.is_some_and(|returned| returned == (METADATA, object.bytes().as_slice()));
    let digest = returned.map_or("-".to_owned(), |(metadata_len, bytes)| {
        digest(metadata_len, bytes)
    });
    let fact = format!("{}:{}:{digest}", object.name(), outcome(&ended));
    (exact, fact, took(&ended))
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

/// What a served start keeps of the steps it answered: each step's fact as its last run left it, a cycle's puts in one fact, and the objects those puts published, in their order. The puts' fact stands below the frame's length and one put's entry, and the published objects number no more than that fact names: ONE LINE EACH WAY refuses a put behind that length.
#[derive(Default)]
pub(crate) struct Service {
    facts: BTreeMap<&'static str, String>,
    published: Vec<Object>,
}

/// What the service does with a request: a reply at once, or the stop, with the loaded requests whose reply stands behind it.
pub(crate) enum Answer {
    Reply(String),
    Stop(Loaded),
}

impl Service {
    /// Records the puts of `fact` and returns their step's reply, which passes where each ended `Published`.
    fn wrote(&mut self, fact: &'static str, puts: &[(Object, Ended)]) -> String {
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
        reply(
            passed,
            fact,
            Record::default().with(fact, text).with("us", us),
        )
    }

    /// Runs the step `ask` through `handle` and returns its reply, or the loaded requests of a stop. WHAT A STEP PASSES ON states which endings pass.
    pub(crate) fn answer(&mut self, ask: Ask, handle: &Handle) -> Answer {
        Answer::Reply(match ask {
            Ask::Fill { seed, limit } => {
                let deadline_us = deadline(handle, limit);
                let put = |object| {
                    (
                        object,
                        settled(handle, deadline_us, || {
                            lend_put(handle, object, deadline_us)
                        }),
                    )
                };
                self.wrote("fill", &Object::fill(seed).map(put))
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
                let (object, deadline_us) =
                    (Object::put(seed, cycle, place), deadline(handle, limit));
                let ended = settled(handle, deadline_us, || {
                    lend_put(handle, object, deadline_us)
                });
                if is(&ended, Outcome::Published) {
                    self.published.push(object);
                }
                self.wrote("put", &[(object, ended)])
            }
            Ask::Get { seed, limit } => {
                let deadline_us = deadline(handle, limit);
                // The walk copies no object: its length is the two sets' lengths, and it takes each object as the chain gives it.
                let fill = Object::fill(seed);
                let count = fill.len() + self.published.len();
                let objects = fill.iter().chain(self.published.iter());
                // A step ends at its deadline: a read at or behind it is not started, and a walk the deadline cut fails the step, whatever the reads it made read.
                let started = |object: &Object| {
                    (handle.now_us() < deadline_us).then(|| read(handle, *object, deadline_us))
                };
                let reads: Vec<_> = objects.map_while(started).collect();
                let text = joined(reads.iter().map(|(_, fact, _)| fact.clone()));
                let us = joined(reads.iter().map(|(.., us)| us.to_string()));
                self.facts.insert("get", text.clone());
                let whole = reads.len() == count;
                let passed = whole && reads.iter().all(|(exact, ..)| *exact);
                reply(
                    passed,
                    "get",
                    Record::default().with("get", text).with("us", us),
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

    /// The step `concurrent-gets`: `gets` gets of the fill set of `seed` from `threads` threads, each with a clone of `handle`. Thread `t` makes the gets `t`, `t + threads` and so on below `gets`, and get `g` reads object `g` modulo the fill set. The fact holds the two counts and then each distinct reading with the gets that gave it; the step passes where every get returned its object's exact bytes. A worker makes no get at or behind the step's deadline, so a step cut there fails by its count, and the words give no fewer gets than threads, so each thread makes a get.
    fn concurrent(
        &mut self,
        handle: &Handle,
        seed: u32,
        (threads, gets): (u32, u32),
        limit: Duration,
    ) -> String {
        let (deadline_us, began) = (deadline(handle, limit), Instant::now());
        let objects = Object::fill(seed);
        let worker = |thread: u32| {
            let handle = handle.clone();
            move || {
                let (mut exact, mut tally) = (0_u32, BTreeMap::new());
                for get in (thread..gets).step_by(threads as usize) {
                    // A step ends at its deadline: a get behind it is not made, and the step then fails by its count of exact gets.
                    if handle.now_us() >= deadline_us {
                        break;
                    }
                    let object = objects[get as usize % objects.len()];
                    let (read_exact, fact, _) = read(&handle, object, deadline_us);
                    exact += u32::from(read_exact);
                    *tally.entry(fact).or_insert(0_u32) += 1;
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
        let text = format!("{threads}/{gets};{}", joined(readings.iter().map(counted)));
        self.facts.insert("concurrent", text.clone());
        let us = began.elapsed().as_micros();
        let pairs = Record::default().with("concurrent", text).with("us", us);
        reply(exact == gets, "concurrent", pairs)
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
        let ended = settled(handle, deadline_us, || lend_put(handle, read, deadline_us));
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
        let put = ticket(lend_put(handle, object, deadline_us));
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

    /// A LOADED STOP REPLIES BEHIND THE END RECORD: the reply's line, formed behind the stop from each request's completion and from `end`, the start's end record, whose publication with a verdict of `ok` is `ended`. It holds how the put ahead of the load ended, the load's put's outcome and each get's, each with whether its admission was published, and the first, second and third count as the record spells them. It passes only where the put ahead of the load was published, the load's put and each get ended `Stopped` with its admission published, the engine counted each get's first send ahead of the stop, the second count is lower than the first, the third stands between the first less the record's own share and the first at each of the first count's page sizes, and the record stands; a put the engine never admitted was never in flight, so it passes no more than a get that was not, and a get whose first frame the transport never took met no stop under load. The environment keeps up to its share of pages to the process's exit, so the third count inside that band is no reading of every page as free. The code names the first of these that does not hold, `prepared`, `put`, `get`, `sent`, `held`, `freed` or `end`.
    pub(crate) fn reply(self, end: &Record, ended: bool) -> String {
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
    Within(stream, Instant::now() + TOLD).write_all(format!("{line}\n").as_bytes())
}

/// `line` where it fits one frame with its line feed, else the failed reply whose code is `check:frame`: a reader takes at most [`FRAME`] bytes of a frame, and a longer reply would reach it cut.
fn framed(line: String) -> String {
    if line.len() < FRAME {
        return line;
    }
    reply(false, "frame", Record::default())
}

/// Whether the other side of `stream` closed its end, the asker for the service and the service for a word whose reply did not come whole: one read that does not wait meets the end of the stream. An asker that waits for its reply has sent its whole line and sends nothing more, so the read then finds nothing to take and says so. A stream whose asker closed its sending half alone reads as closed; the program's asker closes no half.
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

/// A connection to the socket `pinned` holds, through that descriptor, made by `until`: the socket reached is the entry that was read, whatever stands at its name by then. A stream socket's connect has no bound of its own and waits where the listener's queue is full, so it runs on a thread of its own, which holds the pin for it, and this call waits for what is left of the bound. A connect that comes behind the bound is dropped with its thread.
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
    // A thread the system refuses fails the word, with a line that names the thread.
    let unstarted = |error| std::io::Error::other(format!("the connect's thread: {error}"));
    std::thread::Builder::new()
        .spawn(connect)
        .map_err(unstarted)?;
    let left = until.saturating_duration_since(Instant::now());
    let timed_out = |_| Err(std::io::ErrorKind::TimedOut.into());
    awaited.recv_timeout(left).unwrap_or_else(timed_out)
}

/// The asking side of ONE LINE EACH WAY: sends `line` to the service that listens in the state directory `state` and returns its reply's line. The entry `requests` is read through the directory as this call holds it and is held to the rule of owner `trusted`, which admitted the directory, and the connect runs through the entry as it was read, so a path of any length reaches its socket and a link or another user's socket reaches nothing. The whole exchange has one bound, `wait` from this call: the connect, the request's line and the reply each take what is left of it, so a service that accepts nothing, takes no line or sends no whole reply ends the call as timed out. A connect that comes behind the bound is dropped with its thread and writes nothing to the entry.
///
/// # Errors
///
/// Why no reply was read, as a line for the error stream: no service listens, the entry is none a served start binds, the request did not go out, or no whole frame came back in time.
pub(crate) fn asked(
    state: &Path,
    trusted: Trusted,
    line: &str,
    wait: Duration,
) -> Result<String, String> {
    let socket = state.join(SOCKET);
    // The two errors of a state directory no start serves in name an entry the word's reader never gave, so the line says what each shows ahead of it: an entry that does not stand, where the entry is read, and a connect no listener takes, where the connect is made. The same kind of error at the other call shows something else and gets no such sentence.
    let socket = &socket;
    let unreached = |kind: std::io::ErrorKind, shown: &'static str| {
        move |error: std::io::Error| match error.kind() {
            shows if shows == kind => format!("{shown}: {socket:?}: {error}"),
            _ => format!("{socket:?}: {error}"),
        }
    };
    let unbound = unreached(
        std::io::ErrorKind::NotFound,
        "no served start has bound its socket there",
    );
    let unheard = unreached(
        std::io::ErrorKind::ConnectionRefused,
        "no served start listens there",
    );
    let until = Instant::now() + wait;
    let held = HeldDirectory::open(state).map_err(|error| format!("{state:?}: {error}"))?;
    let pinned = pinned(&held, trusted).map_err(unbound)?;
    let stream = dialed(pinned, until).map_err(unheard)?;
    let line = format!("{line}\n");
    let sent = Within(&stream, until).write_all(line.as_bytes());
    sent.map_err(|error| format!("the request: {error}"))?;
    let mut frame = Vec::new();
    let within = Within(&stream, until);
    if !read_frame(&mut BufReader::new(within), &mut frame) {
        // A service that closed its end ended no wait of the word's: the sentence of a reply that did not come in time is for a connection that still stands.
        let line = if left(&stream) { CLOSED } else { UNANSWERED };
        return Err(line.to_owned());
    }
    frame.pop();
    String::from_utf8(frame).map_err(|_| "the reply is no text".to_owned())
}

/// The pairs of `reply`, a reply's line, where its first word is `ok`, whole: `ok` alone or `ok` ahead of a space. A longer word, as `okay`, is no `ok`.
pub(crate) fn passed(reply: &str) -> Option<&str> {
    let pairs = reply.strip_prefix("ok")?;
    (pairs.is_empty() || pairs.starts_with(' ')).then_some(pairs)
}

/// Where the fact `fact` of a status, whose text is `read`, parts from `given`, the text the check's words give it, as a sentence: the first entry, of those a comma ends, that the two do not share, as each holds it, and for a text that ends ahead of the other, that it ends there.
fn parted(fact: &str, read: &str, given: &str) -> String {
    let (mut read, mut given) = (read.split(','), given.split(','));
    loop {
        match (read.next(), given.next()) {
            (Some(read), Some(given)) if read == given => {}
            (Some(read), Some(given)) => {
                return format!(
                    "the status reads {fact}={read} where the check's words give {given}"
                );
            }
            (None, Some(given)) => {
                return format!("the status's {fact} ends where the check's words give {given}");
            }
            (Some(read), None) => {
                return format!(
                    "the status reads {fact}={read} where the fact the check's words give ends"
                );
            }
            // Two texts with the same entries are one text, which this call is not asked about.
            (None, None) => return format!("the status reads {fact} as the check's words give it"),
        }
    }
}

/// `check requests`: holds the facts of `status`, a served start's reply to `status`, to the facts this call derives from its own words, and returns the reason code of the first that was not read or does not hold, `check:` with the fact's name, or `None` where all hold. THE SEED GIVES EVERY BYTE: the bytes and the digests of the expected readings are formed here, from `seed` and `cycle` alone. Which puts the start made is the status's own word: the check takes the set of puts from the put fact, holds each to the generation this seed and cycle give, their sum, and asks a read of each.
///
/// Beside the code stands a sentence for the error stream: what the status reads where that fact first parts from the fact the words give, and what the words give there. A check judges a start by its own words, so a slip in them fails a start whose every step passed; the sentence sets the two readings side by side, as a status of generation 7 beside words that give generation 8, and decides nothing between them.
///
/// The facts in order: `status`, a reply whose first word is `ok` and whose every other word is a pair of a key, not empty, given once; `fill`, the fill set's four puts, each `Published`; `put`, one put or more, each `Published` and each of an object of the generation this seed and cycle give, so a put of another seed and cycle with the same sum reads as one of these; `get`, the fill set and each of those objects, each `Complete` with the digest of its bytes; `miss`, the seed's absent key by its name with `Missing`; `concurrent`, `gets` gets from `threads` threads, each `Complete` with its object's digest.
pub(crate) fn check(
    status: Option<&str>,
    seed: u32,
    cycle: u32,
    (threads, gets): (u32, u32),
) -> Option<(&'static str, String)> {
    let unread = |why: String| Some(("check:status", why));
    let Some(reply) = status else {
        return unread("no status was read".to_owned());
    };
    let Some(pairs) = passed(reply) else {
        return unread(format!("the service answered {reply:?}"));
    };
    let mut facts = BTreeMap::new();
    // The pairs stand behind `ok`, each behind one space. A word that is no pair, a pair with no key, and a key given twice, make the status one this check does not read.
    for pair in pairs.split(' ').skip(1) {
        let Some((key, value)) = pair.split_once('=') else {
            return unread(format!("the status holds {pair:?}, which is no pair"));
        };
        if key.is_empty() {
            return unread(format!("the status holds {pair:?}, a pair with no key"));
        }
        if facts.insert(key, value).is_some() {
            return unread(format!("the status gives {key} twice"));
        }
    }
    let fill = Object::fill(seed);
    let complete = |object: &Object| {
        let read = digest(METADATA, &object.bytes());
        format!("{}:Complete:{read}", object.name())
    };
    let filled: Vec<String> = fill.iter().map(complete).collect();
    let published = |object: &Object| format!("{}:Published", object.name());
    let generation = seed.wrapping_add(cycle);
    let put = |put: &str| {
        let object = Object::named(put.strip_suffix(":Published")?)?;
        (object.number >= PUT_FIRST && object.generation == generation).then_some(object)
    };
    let puts: Option<Vec<Object>> =
        (facts.get("put")).and_then(|puts| puts.split(',').map(put).collect());
    let got = puts.as_ref().map(|puts| {
        let puts = puts.iter().map(complete);
        joined(filled.iter().cloned().chain(puts))
    });
    // Get `g` reads object `g` modulo the fill set, so an object's count is the gets' quotient by the set and one more for a place under the remainder.
    let asked = gets as usize;
    let mut readings = BTreeMap::new();
    for (place, reading) in filled.iter().enumerate() {
        let count = asked / filled.len() + usize::from(place < asked % filled.len());
        if count > 0 {
            *readings.entry(reading.as_str()).or_insert(0_usize) += count;
        }
    }
    let counted = |(fact, count): (&&str, &usize)| format!("{fact}:{count}");
    let concurrent = format!("{threads}/{gets};{}", joined(readings.iter().map(counted)));
    let missing = format!("{}:Missing", Object::absent(seed).name());
    // What a fact of the status reads where it first parts from the text the words give it; `None` for a fact that reads as given.
    let parts = |fact: &str, given: &str| {
        let Some(read) = facts.get(fact).copied() else {
            return Some(format!("the status holds no {fact}"));
        };
        (read != given).then(|| parted(fact, read, given))
    };
    if let Some(parts) = parts("fill", &joined(fill.iter().map(published))) {
        return Some(("check:fill", parts));
    }
    // The words give the put fact no text, since the status names the start's puts: the fact fails at its first entry that is no published put of the words' generation.
    let Some(got) = got else {
        let entries = facts.get("put").map(|puts| puts.split(','));
        let refused = entries.and_then(|mut entries| entries.find(|entry| put(entry).is_none()));
        let parts = refused.map_or("the status holds no put".to_owned(), |entry| {
            format!(
                "the status reads put={entry} where the check's words give published puts of generation {generation}, numbered from {PUT_FIRST}"
            )
        });
        return Some(("check:put", parts));
    };
    let given = [
        ("check:get", "get", got),
        ("check:miss", "miss", missing),
        ("check:concurrent", "concurrent", concurrent),
    ];
    (given.into_iter())
        .find_map(|(code, fact, given)| parts(fact, &given).map(|parts| (code, parts)))
}

#[cfg(all(test, not(loom)))]
#[path = "words_tests.rs"]
mod tests;
