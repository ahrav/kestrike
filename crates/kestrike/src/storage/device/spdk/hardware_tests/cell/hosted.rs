//! `KESTRIKE_CELL_CLOCK` selects the clock of the cell's own owner in an exercise, `KESTRIKE_CELL_LIFETIME` gives one
//! key of its fills a lifetime, and `KESTRIKE_CELL_RESTART` has `check` judge the cycle as a restart under the host's
//! own clock.
//!
//! Invariants:
//!
//! - UNSET-IS-SCRIPTED: an unset word and `scripted` name the made clock, under which the owner attaches through
//!   its rig as it does with no word. `segment` attaches every volume through [`Clocked`] over [`Clocks`]. Any
//!   other word is an error ahead of every act on a device.
//! - ONE-CLOCK-A-DIRECTORY: all tenures of one state directory use one provider. An owner under `segment` lodges
//!   [`CLOCK_MARK`] ahead of its tenure ([`entered`]), [`held`] refuses a start and an owner whose provider
//!   differs from the directory's, and [`held_to`] refuses a `fill` and a `check` whose word names another clock
//!   than the last start's open record states.
//! - STATED: on a thread where an owner stated its clock ([`stating`]) the open, ready and end records hold the
//!   `clock` object, in the form the gated owner's open record holds it. A record with no `clock` member reads as
//!   the made clock's.
//! - ONE-READING: a record's reading is one reading the owner took: of its own reader ahead of its first write,
//!   behind its open and at the publish of a key with a lifetime, or of its volume's report behind a publish. The
//!   end record counts the publishes whose reading was not trusted.
//! - TRUSTED-AHEAD: under `segment` [`owning`] reads the provider once ahead of the owner's first write and
//!   returns an error for a reading that is not trusted.
//! - ONE-LIFETIME: [`expires_at`] gives a deadline to the fills of the one key the owner's word names, behind a
//!   trusted reading alone, and `u64::MAX` to every other fill, and on a thread with no stated clock to every fill.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use serde_json::{Value, json};

use super::channel::{Call, Replied, Reply};
use super::clocked::{Clocked, Clocks, Provider, VARIABLE};
use super::commands::{
    self, Publish, Put, Seam, Seen, Var, inputs, outside_state, pinned, state_held,
};
use super::exercise::{self, Exercise, USAGE, last_start, opening, ordinals, record_name, serve};
use super::inputs::{Base, Reader};
use super::ledger::{Book, Ledger};
use super::measure::tagged;
use super::ops::{Op, Request};
use super::owner::{
    Attach, CellRig, Cut, OpenRecord, Opened, OwnerFile, Shape, Storages, Tenure, open,
};
use super::pattern::{DEFAULT_KEYS, Pattern};
use super::rules::{CLOCK_MARK, Clock, Composition, Event, Opening, Said};
use super::state;
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{PhysicalClock, Trust};

pub(crate) const LIFETIME: &str = "LIFETIME";
pub(crate) const RESTART: &str = "RESTART";
/// The one word of [`RESTART`].
pub(crate) const HOST_CLOCK: &str = "host-clock";
const LIVED: &str = "lifetime";
const LIVED_FORM: u64 = 1;
/// The span around a key's end inside which a read states neither side, in nanoseconds: the product keeps a
/// deadline in whole seconds, and the fill's reading and the owner's own stand a contract's uncertainty apart.
const END_SLACK_NS: u64 = 2_000_000_000;
/// The longest lifetime a word may state, in seconds: ten years.
const LIFETIME_MOST_S: u64 = 315_360_000;

/// A refusal of one of the three words prints `WORDS` ahead of the cell's usage text.
pub(crate) const WORDS: &str = "\
The fixture owner's start, its owner, and fill and check behind a fixture owner's open record also read:
  KESTRIKE_CELL_CLOCK        unset, or scripted: the owner's volume reads a made clock that reports each reading
                             trusted, as it does with no word. segment: the owner opens the shipped clock
                             provider with the measure's arguments and attaches each volume under a reader of
                             it, and its storage takes the shipped clock's contract. Another word, the empty
                             one included, exits 2 ahead of every act on a device. start hands its unit the
                             word segment and no other. A run counts as one under the host's own clock only
                             under segment: a run with no word is a made clock's
  KESTRIKE_CELL_LIFETIME     unset, or <key>:<seconds> under KESTRIKE_CELL_CLOCK=segment: the key, below the
                             pattern's key count, whose fills the owner publishes with a deadline that many
                             seconds, 1 to 315360000, behind the owner's reading of CLOCK_MONOTONIC at the
                             publish; every other fill is published with none. Another form, a key the
                             pattern does not hold, 0 seconds, a life past that range, and the word beside
                             the made clock exit 2. start hands its unit the word
  KESTRIKE_CELL_RESTART      unset, or host-clock: check judges the cycle as a restart under the host's own
                             clock, behind a fixture owner's and a gated owner's open record alike, with no
                             event and no instant. start, the owner, fill and check exit 2 on another
                             word, and check on a cycle that holds a hold record where it connects
Under either word of the clock the owner's open record holds four members more. clock and load have the form
of the gated owner's record: clock is an object of provider, reading and reason, and load is null or, beside a
warm open under segment, an object of installed and omitted, the counts of the warm load's report, and cause
and reason, that report's refusal class and clock reason, each null where the report holds none; a build of
the binding file's start form states both null, since the start commit's report gives neither. Under segment
provider reads segment, reading reads trusted, untrusted or unread, and reason is the reader's cause beside
untrusted and else null. Under the made clock provider reads scripted and reading and reason are null: a made
clock never states trusted. clock_ahead reads trusted under segment and null under the made clock: the
owner's reading ahead of its first write. host is an object of instance and boot_id, the instance and the boot
the owner runs on, or null where it read neither. The ready record holds clock, and the end record holds clock
and untrusted_publishes. A record with no clock member, as an earlier build wrote it, reads as the made
clock's and never as the host's.
What a record's reading says: it is one reading that the owner took, and no more. The open and the ready
record state the owner's reading of its own reader behind its open, and unread beside a refused open. The end
record states the last reading the owner has: its own reader's, or the one its volume reported behind its last
publish of a fill. untrusted_publishes counts the publishes of the tenure whose reading was not trusted, the
one the owner refused for a lifetime among them. A clock that is not trusted between two readings and is
trusted again at the next shows in no record.
Under segment the owner reads the provider once ahead of its first write to the state directory. A provider
that does not open and a reading that is not trusted exit 2 with the reader's cause, with no tenure entered and
nothing written.
One clock a directory. Under segment the owner lodges cell-clock, one line, in the state directory ahead of its
tenure, and the record stands until a wipe. A start and an owner under segment exit 2 over a state directory
that holds no cell-clock and in which an earlier start entered a tenure or the soak store's directory stands:
an owner under the made clock wrote that volume. A start and an owner under the made clock exit 2 over a state
directory that holds cell-clock. An entry at that name of other bytes exits 2 under either word. start's wait
fails on an open record of another clock than its own word. fill and check exit 2 ahead of their connection
where their word names another clock than the last start's open record states, for an open record under
segment over a state directory with no cell-clock, and for one of the made clock over a state directory that
holds it.
The owner publishes each fill of the lifetime's key behind one reading of its own reader. Where that reading
is not trusted it publishes nothing: the fill ends with an error, the key stays as it stood, and the reading
is the last the owner has. fill under a lifetime exits 2 where the key's last act of the pattern is no fill.
It reads the provider ahead of each fill of the key and behind the owner's acknowledgment, and then publishes
cell-lifetime.<ordinal> of the last start: one line that states the form, the run, the cycle, the ordinal, the
key, the fill's version, the seconds, and the end of the key's life by the run's clock, which lies between
end_earliest_ns, the earliest bound of the reading ahead of the fill with the seconds added, and
end_latest_ns, the latest bound of the reading behind the acknowledgment with the seconds added; a bound is
null where fill's reading was not trusted. The stored pair is the product's, made from the owner's reading
between those two.
check under a lifetime exits 2 where no cell-lifetime record of the cycle stands at or below the last start,
where the latest does not read, and where it states another key or another count of seconds than the word. It
reads the provider ahead of the key's first read and behind its reply and adds the member lifetime to RESULT:
the key, the version, the seconds, end_earliest_ns and end_latest_ns as the record states them,
read_earliest_ns and read_latest_ns, the earliest bound of its reading ahead of the read and the latest bound
of its reading behind the reply, read (ahead where read_latest_ns stands 2 seconds or more below
end_earliest_ns, behind where read_earliest_ns stands 2 seconds or more above end_latest_ns, and at elsewhere
and where a reading was not trusted) and found (bytes for a hit of the pattern's bytes at that version, miss,
or other). Where the cell's verdict passes, check reads check:lifetime-lost for another answer than bytes
ahead of the end, check:lifetime-outlived for another answer than a miss behind it, and check:lifetime-at-end
for a read at the end. Where the cell's verdict fails rule 3 and the key, read behind its end, is the one key
whose last ledger line is a fill and whose first read answered no hit, check reads check:lifetime-ended: the
check came behind the key's end, and shows no entry that came back.
check under KESTRIKE_CELL_RESTART=host-clock, and under KESTRIKE_CELL_EXERCISE=volume-in-service, holds the
cell's report back, judges the cycle where the cell's verdict passes, and publishes cell-check.<ordinal> and
RESULT with the member restart: clock, the clock object of the judged open record; attaches, one entry for
each start of the cycle that left an accepted open record, with its ordinal, open and end, the clock objects
of its open and its end record, end null where none stands, untrusted_publishes as its end record states it,
and host, the object its open record states or the words not stated; load, the judged record's, or null;
alive, the count of keys whose last ledger line ahead of this check is a fill; and shows, which reads an open
under a made clock where an attach ran the made clock, and else null. It gives no pass, and names the first of
these that holds: check:made-clock, an open or an end record of the cycle is the made clock's or states no
clock; check:clock-untrusted, an open or an end record of the cycle states another reading than trusted, or
an end record counts a publish whose reading was not trusted or states no count; check:host-unstated, under
the exercise's word alone, an open record of the cycle states no host, so the two clocks may never have met;
check:open-not-warm, the judged open is no warm open; check:load-short, the load installed fewer entries
than alive; check:key-rewritten, the ledger holds a row under the judged open's session or this check wrote a
key again. A warm load that left an entry out under a trusted reading gets no verdict of the cell's check,
which exits 1 with no RESULT, with the word as without it. Under the exercise's word check also asks a
lifetime: check:lifetime-unstated where the command names none, and check:lifetime-ended where the key was
not read ahead of its end with its bytes. A check with neither word judges as the cell's rules do: behind a
warm open under an untrusted reading it writes each missing key again and can pass.
What the host needs for a trusted reading: the clock daemon's segment and the marker device /dev/vmclock0, as
the measure's usage text states them. A build of the binding file's start form opens the start commit's own
reader over /var/run/clockbound/shm0, which can read trusted on x86-64 alone: on every other host its owner
exits 2 ahead of its first write with the reader's cause.";

fn refused(short: &str, rule: &str) -> String {
    format!("{}: {rule}\n{WORDS}", Reader::name(short))
}

/// The words one command of the cell's own owner reads: the clock, and the lifetime of one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) provider: Provider,
    pub(crate) lifetime: Option<Lifetime>,
}

/// One key of the pattern and the seconds each of its fills lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lifetime {
    pub(crate) key: u64,
    pub(crate) seconds: u64,
}

impl Lifetime {
    fn parse(word: &str) -> Option<Self> {
        let (key, seconds) = word.split_once(':')?;
        let plain = |digits: &str| {
            let canonical = digits == "0" || !digits.starts_with('0');
            let digits = (canonical && digits.bytes().all(|byte| byte.is_ascii_digit()))
                .then_some(digits)
                .filter(|digits| !digits.is_empty());
            digits.and_then(|digits| digits.parse::<u64>().ok())
        };
        let (key, seconds) = (plain(key)?, plain(seconds)?);
        (1..=LIFETIME_MOST_S)
            .contains(&seconds)
            .then_some(Self { key, seconds })
    }

    fn word(self) -> String {
        format!("{}:{}", self.key, self.seconds)
    }
}

/// `provider` reads the clock's word: unset and `scripted` are the made clock and `segment` the shipped provider.
///
/// # Errors
///
/// `provider` returns the variable's name with [`WORDS`] for every other word, the empty one included, and for a
/// value that is not UTF-8.
pub(crate) fn provider(var: Var<'_>) -> Result<Provider, String> {
    let rule = "unset, scripted or segment";
    let word = Reader(var).set(VARIABLE);
    match word.map_err(|_| refused(VARIABLE, rule))?.as_deref() {
        None | Some(Clock::SCRIPTED) => Ok(Provider::Scripted),
        Some(Clock::SEGMENT) => Ok(Provider::Segment),
        Some(_) => Err(refused(VARIABLE, rule)),
    }
}

/// `restart` reads [`RESTART`]: whether the word names the restart under the host's own clock.
///
/// # Errors
///
/// `restart` returns the variable's name with [`WORDS`] for a word other than [`HOST_CLOCK`].
fn restart(var: Var<'_>) -> Result<bool, String> {
    let rule = "unset, or host-clock";
    match Reader(var)
        .set(RESTART)
        .map_err(|_| refused(RESTART, rule))?
    {
        None => Ok(false),
        Some(word) if word == HOST_CLOCK => Ok(true),
        Some(_) => Err(refused(RESTART, rule)),
    }
}

/// `words` reads the clock's word and the lifetime's for a pattern of `keys` keys, and holds the restart's word
/// to its form, so each command that reads the clock turns an unfit word of the three away by its name.
///
/// # Errors
///
/// `words` returns the errors of [`provider`], and the lifetime's name with [`WORDS`] for a lifetime of another
/// form than `<key>:<seconds>`, of a key at or above `keys` or of a count of seconds outside its range, and for
/// a lifetime beside the made clock; and the errors of [`restart`].
pub(crate) fn words(var: Var<'_>, keys: u64) -> Result<Words, String> {
    let provider = provider(var)?;
    let rule = "unset, or <key>:<seconds> of a key below the pattern's count and 1 to 315360000 seconds, \
                under KESTRIKE_CELL_CLOCK=segment";
    let word = Reader(var).set(LIFETIME);
    let lifetime = match word.map_err(|_| refused(LIFETIME, rule))? {
        None => None,
        Some(word) => {
            let lifetime = Lifetime::parse(&word).filter(|lifetime| lifetime.key < keys);
            let held = lifetime.filter(|_| provider == Provider::Segment);
            Some(held.ok_or_else(|| refused(LIFETIME, rule))?)
        }
    };
    restart(var)?;
    Ok(Words { provider, lifetime })
}

impl Words {
    /// The variables `start` hands its unit: the clock's under `segment` alone, and the lifetime's where one is named.
    pub(crate) fn passed(&self) -> Vec<(String, String)> {
        let clock = (self.provider == Provider::Segment)
            .then(|| (Reader::name(VARIABLE), Clock::SEGMENT.to_owned()));
        let lifetime = self
            .lifetime
            .map(|lifetime| (Reader::name(LIFETIME), lifetime.word()));
        clock.into_iter().chain(lifetime).collect()
    }
}

fn clock_word(provider: Provider) -> &'static str {
    match provider {
        Provider::Scripted => "the made clock",
        Provider::Segment => "the shipped clock provider",
    }
}

/// `held` holds `provider` to the clock the state directory's volume was written under, which the mark
/// [`CLOCK_MARK`] states: an owner under the shipped provider lodges it ahead of its tenure. `ordinal` is the start
/// that asks, and `None` for a start that has no ordinal yet, below which every start of the directory stands.
///
/// # Errors
///
/// `held` returns the clock's name with [`WORDS`]: under the made clock where the mark stands; under the shipped
/// provider where no mark stands and an earlier start entered a tenure or the soak store's directory stands; for
/// an entry at the mark's name of other bytes; and where the mark, the store's entry or the directory's entries
/// cannot be read.
pub(crate) fn held(provider: Provider, dir: &Path, ordinal: Option<u64>) -> Result<(), String> {
    let (shipped, made) = (
        clock_word(Provider::Segment),
        clock_word(Provider::Scripted),
    );
    let other = |found: &str, wrote: &str, named: &str| {
        refused(
            VARIABLE,
            &format!(
                "{found}: an owner under {wrote} wrote this state directory's volume, and this command names \
                 {named}; a wipe of the state directory begins a cycle under the other clock"
            ),
        )
    };
    let marked = exercise::clock_marked(dir).map_err(|why| refused(VARIABLE, &why))?;
    match (provider, marked) {
        (Provider::Segment, true) | (Provider::Scripted, false) => Ok(()),
        (Provider::Scripted, true) => Err(other(&format!("{CLOCK_MARK} stands"), shipped, made)),
        (Provider::Segment, false) => match unmarked(dir, ordinal)? {
            None => Ok(()),
            Some(found) => {
                let found = format!("no {CLOCK_MARK} stands and {found}");
                Err(other(&found, made, shipped))
            }
        },
    }
}

fn unmarked(dir: &Path, ordinal: Option<u64>) -> Result<Option<String>, String> {
    let store = crate::soak::STORE_DIR;
    match std::fs::symlink_metadata(dir.join(store)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => return Ok(Some(format!("{store} stands"))),
        Err(error) => return Err(refused(VARIABLE, &format!("{store}: {:?}", error.kind()))),
    }
    let entered = ordinals(dir, "tenure").map_err(|error| {
        refused(
            VARIABLE,
            &format!("the state directory: {:?}", error.kind()),
        )
    })?;
    let earlier = entered
        .into_iter()
        .filter(|start| ordinal.is_none_or(|own| *start < own))
        .min();
    Ok(earlier.map(|earlier| format!("start {earlier} entered a tenure")))
}

/// `entered` is [`held`] for the owner of start `ordinal`, which under the shipped provider then lodges the mark,
/// its first write to the state directory. An owner that finds the mark lodged goes on.
///
/// # Errors
///
/// `entered` returns the errors of [`held`], and the clock's name with [`WORDS`] where the mark cannot be lodged
/// or another entry took its name.
pub(crate) fn entered(provider: Provider, dir: &Path, ordinal: u64) -> Result<(), String> {
    held(provider, dir, Some(ordinal))?;
    if provider == Provider::Scripted {
        return Ok(());
    }
    match state::lodged_first(dir, CLOCK_MARK, Clock::mark().as_bytes()) {
        Ok(()) => Ok(()),
        Err(error) if state::replaced(&error) => match exercise::clock_marked(dir) {
            Ok(true) => Ok(()),
            Ok(false) => Err(refused(
                VARIABLE,
                &format!("{CLOCK_MARK} left its name behind its lookup"),
            )),
            Err(why) => Err(refused(VARIABLE, &why)),
        },
        Err(error) => Err(refused(
            VARIABLE,
            &format!("{CLOCK_MARK}: {:?}", error.kind()),
        )),
    }
}

/// `held_to` holds the clock word of a `fill` or a `check` to the open record it admitted. Behind a gated owner's
/// record it holds nothing: those commands take the provider from that record.
///
/// # Errors
///
/// `held_to` returns the clock's name with [`WORDS`] where `open` is a fixture owner's record of another clock
/// than `provider`.
pub(crate) fn held_to(provider: Provider, open: &Opening) -> Result<(), String> {
    let stated = match (&open.clock, open.composition) {
        (_, Composition::Cache { .. }) => return Ok(()),
        (Clock::Scripted, Composition::Fixture) => Provider::Scripted,
        (Clock::Segment(..), Composition::Fixture) => Provider::Segment,
    };
    if stated == provider {
        return Ok(());
    }
    Err(refused(
        VARIABLE,
        &format!(
            "the last start's open record states {}, and this command names {}: one cycle runs on one clock",
            clock_word(stated),
            clock_word(provider)
        ),
    ))
}

type Ticks = Box<dyn Fn() -> Option<u64>>;

/// The clocks an owner runs under: the readers of its attaches, its own reader of the shipped provider, which is
/// `None` under the made clock, and the monotonic clock in nanoseconds that its storage and a lifetime share.
pub(crate) type Hosted = (Clocks, Option<Box<dyn PhysicalClock>>, Ticks);

/// What the cell's own owner holds of its clock for one tenure: the readers of its attaches, its own reader, the
/// last reading it has, the lifetime its word names, and what its open record states of its load and its host.
pub(crate) struct Owned {
    clocks: Clocks,
    reader: RefCell<Option<Box<dyn PhysicalClock>>>,
    /// The last reading the owner has: its own reader's, or the one its volume reports behind a publish.
    last: RefCell<Said>,
    /// The publications whose reading was not trusted.
    untrusted: Cell<u64>,
    lifetime: Option<Lifetime>,
    /// A reading of `CLOCK_MONOTONIC` in nanoseconds, which a lifetime counts from. [`Clocks`] feeds the storage
    /// readings of the same clock, so a deadline and the storage's tick share one scale.
    ticks: Ticks,
    /// The open record's member `load`: null until a warm open under the shipped provider read its volume.
    load: RefCell<Value>,
    /// The open record's member `host`: null until the owner read its instance and its boot.
    host: RefCell<Value>,
}

impl Owned {
    pub(crate) fn over((clocks, reader, ticks): Hosted, lifetime: Option<Lifetime>) -> Self {
        Self {
            clocks,
            reader: RefCell::new(reader),
            last: RefCell::new(Said::Unread),
            untrusted: Cell::new(0),
            lifetime,
            ticks,
            load: RefCell::new(Value::Null),
            host: RefCell::new(Value::Null),
        }
    }

    pub(crate) fn clocks(&self) -> &Clocks {
        &self.clocks
    }

    /// `at` states the instance and the boot the owner runs on, for the member `host` of its open record.
    pub(crate) fn at(&self, instance: &str, boot: &str) {
        *self.host.borrow_mut() = json!({"instance": instance, "boot_id": boot});
    }

    /// One reading of the owner's own reader, which becomes the last reading it has. `None` under the made clock.
    fn read(&self) -> Option<Said> {
        let mut reader = self.reader.borrow_mut();
        let said = match reader.as_mut()?.read().trust {
            Trust::Trusted => Said::Trusted,
            Trust::Untrusted(cause) => Said::Untrusted(format!("{cause:?}")),
        };
        *self.last.borrow_mut() = said.clone();
        Some(said)
    }

    /// The clock object of a record the owner writes now.
    fn clock(&self) -> Clock {
        match self.clocks.shipped() {
            true => Clock::Segment(self.last.borrow().clone(), None),
            false => Clock::Scripted,
        }
    }
}

thread_local! {
    /// The clock the owner on this thread stated: the writers of its records and the hooks of its fills read it.
    static OWNED: RefCell<Option<Rc<Owned>>> = const { RefCell::new(None) };
}

/// `Stating` restores the earlier statement of its thread at its drop, on return and on unwind.
#[must_use = "the earlier statement is restored when this guard drops"]
pub(crate) struct Stating(Option<Rc<Owned>>, std::marker::PhantomData<*const ()>);

impl Drop for Stating {
    fn drop(&mut self) {
        OWNED.set(self.0.take());
    }
}

/// `stating` makes `owned` the clock the calling thread's owner states until the guard drops.
pub(crate) fn stating(owned: &Rc<Owned>) -> Stating {
    Stating(
        OWNED.replace(Some(Rc::clone(owned))),
        std::marker::PhantomData,
    )
}

/// The object a record holds as its member `clock`: the provider, the reading and its reason, in the form the
/// gated owner's open record holds them. The made clock states the provider `scripted` with no reading.
pub(crate) fn clock_object(clock: &Clock) -> Value {
    match clock.members() {
        Some((object, _)) => object,
        None => json!({"provider": Clock::SCRIPTED, "reading": null, "reason": null}),
    }
}

/// What a ready or an end record states of its owner's clock: the member `clock`, and in an end record the
/// member `untrusted_publishes`, the publications of the tenure whose reading was not trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stated {
    pub(crate) clock: Clock,
    pub(crate) untrusted: Option<u64>,
}

impl Stated {
    /// `lay` writes the members into `value`, a ready or an end record.
    pub(crate) fn lay(&self, value: &mut Value) {
        value["clock"] = clock_object(&self.clock);
        if let Some(untrusted) = self.untrusted {
            value["untrusted_publishes"] = untrusted.into();
        }
    }

    /// `read` is the statement of a record's value: `Some(None)` for a record with neither member, and `None`
    /// for a count with no clock, a clock that [`Clock::stated`] refuses and a count that is no whole number.
    pub(crate) fn read(value: &Value) -> Option<Option<Self>> {
        let untrusted = match value.get("untrusted_publishes") {
            None => None,
            Some(count) => Some(count.as_u64()?),
        };
        match value.get("clock") {
            None => untrusted.is_none().then_some(None),
            Some(clock) => {
                let clock = Clock::stated(clock)?;
                Some(Some(Self { clock, untrusted }))
            }
        }
    }
}

/// `stated` is what the calling thread's owner states of its clock in a ready record, and with `ended` in an end
/// record; `None` on a thread with no such owner.
pub(crate) fn stated(ended: bool) -> Option<Stated> {
    OWNED.with_borrow(|owned| {
        let owned = owned.as_deref()?;
        Some(Stated {
            clock: owned.clock(),
            untrusted: ended.then(|| owned.untrusted.get()),
        })
    })
}

/// `open_members` is the four members the calling thread's owner adds to its open record: `clock` and `load` as
/// the gated owner's record holds them, `clock_ahead`, the reading ahead of the owner's first write, and `host`.
/// A `refused` open attached no volume, so under the shipped provider its record states the reading `unread`.
/// `None` on a thread with no such owner.
pub(crate) fn open_members(refused: bool) -> Option<[(&'static str, Value); 4]> {
    OWNED.with_borrow(|owned| {
        let owned = owned.as_deref()?;
        let ahead = owned.clocks.shipped().then_some("trusted");
        let clock = match owned.clock() {
            Clock::Segment(..) if refused => Clock::Segment(Said::Unread, None),
            clock => clock,
        };
        Some([
            ("clock", clock_object(&clock)),
            ("load", owned.load.borrow().clone()),
            ("clock_ahead", json!(ahead)),
            ("host", owned.host.borrow().clone()),
        ])
    })
}

/// `owned_members` holds the two members a fixture owner's open record states beside `clock` and `load`:
/// `clock_ahead` reads `trusted` beside the shipped provider and null beside the made clock, and `host` is null
/// or an object of the two texts `instance` and `boot_id`.
pub(crate) fn owned_members(clock: &Clock, ahead: &Value, host: &Value) -> bool {
    let read = match clock {
        Clock::Scripted => ahead.is_null(),
        Clock::Segment(..) => ahead.as_str() == Some("trusted"),
    };
    let text = |member: &str| host.get(member).is_some_and(Value::is_string);
    let placed = host.as_object().is_some_and(|object| object.len() == 2);
    read && (host.is_null() || (placed && text("instance") && text("boot_id")))
}

/// `expires_at` is the deadline of a fill of `key` in the storage's ticks: `u64::MAX` for every key but the one
/// the owner's word names, and on a thread with no stated clock. For the named key the owner reads its own
/// reader at the publish: where that reading is trusted the deadline is the owner's reading of its monotonic
/// clock and the lifetime, and 0, which the publish refuses as expired, where that clock gives none. Where the
/// reading is not trusted `expires_at` is `None`: the stored pair would be made from a reading nobody vouches
/// for, so the fill ends ahead of its publish, and the reading stays the last the owner has.
pub(crate) fn expires_at(key: u64) -> Option<u64> {
    OWNED.with_borrow(|owned| {
        let lived = owned.as_deref().and_then(|owned| {
            let lifetime = owned.lifetime.filter(|lifetime| lifetime.key == key)?;
            Some((owned, lifetime.seconds.checked_mul(1_000_000_000)))
        });
        let Some((owned, life)) = lived else {
            return Some(u64::MAX);
        };
        if owned.read() != Some(Said::Trusted) {
            owned.untrusted.set(owned.untrusted.get() + 1);
            return None;
        }
        let end = life.zip((owned.ticks)());
        Some(
            end.and_then(|(life, now)| now.checked_add(life))
                .unwrap_or(0),
        )
    })
}

/// `published` reads the report of `volume`'s clock behind a publish: the provider's reading at that publish
/// becomes the last the calling thread's owner has, and a reading that is not trusted is counted. It reads
/// nothing under the made clock.
pub(crate) fn published<D: crate::storage::Disk>(volume: &RigVolume<'_, '_, D>) {
    OWNED.with_borrow(|owned| {
        let Some(owned) = owned.as_deref().filter(|owned| owned.clocks.shipped()) else {
            return;
        };
        let said = match volume.report().clock.trust {
            None => Said::Unread,
            Some(Trust::Trusted) => Said::Trusted,
            Some(Trust::Untrusted(cause)) => Said::Untrusted(format!("{cause:?}")),
        };
        if said != Said::Trusted {
            owned.untrusted.set(owned.untrusted.get() + 1);
        }
        *owned.last.borrow_mut() = said;
    });
}

fn load_of<D: crate::storage::Disk>(volume: &RigVolume<'_, '_, D>) -> Value {
    let (installed, omitted) = {
        let warm = &volume.recovery_report().warm;
        (warm.installed, warm.omitted)
    };
    let (cause, reason) = super::binding::warm_refusal(volume);
    json!({"installed": installed, "omitted": omitted, "cause": cause, "reason": reason})
}

/// `opened` is the owner's [`open`] under `owned`'s clock. Under the made clock it hands `open` the rig itself.
/// Under the shipped provider it draws the readers of one open, whose warm attach and cold fallback take one
/// each, and attaches through [`Clocked`]. Behind an accepted open the owner takes one reading of its own
/// reader, which its open record states, and reads the load's counts of a warm open. Behind a refused open the
/// record states no reading. A draw that fails is a refused open of the reason code `clock-provider` with
/// nothing attached.
pub(crate) fn opened<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    owned: &Owned,
    dir: &Path,
    shape: &Shape,
    storages: &'s Storages,
    attach: &mut dyn Attach,
) -> (OpenRecord, Option<Tenure<'s, 'a, R::Disk>>) {
    let clocks = &owned.clocks;
    if !clocks.shipped() {
        return open(rig, dir, shape, storages, attach);
    }
    *owned.last.borrow_mut() = Said::Unread;
    if let Err(Cut { what, .. }) = clocks.draw(1) {
        let record = OpenRecord {
            reason: Some(what),
            ..commands::refusal("clock-provider")
        };
        return (record, None);
    }
    let mut clocked = Clocked::over(rig, clocks);
    let (record, tenure) = open(&mut clocked, dir, shape, storages, attach);
    if let Some(tenure) = &tenure {
        owned.read();
        if record.open == Opened::Warm {
            *owned.load.borrow_mut() = load_of(tenure.volume());
        }
    }
    (record, tenure)
}

/// `served_under` is the owner's [`serve`] under `owned`'s clock. Under the made clock the rig serves as it does
/// with no word. Under the shipped provider it serves through [`Clocked`], so each turn feeds the storage the
/// owner's clock, as the open's attach did.
///
/// # Errors
///
/// `served_under` returns the cut of [`serve`].
pub(crate) fn served_under<'a, R: CellRig<'a>>(
    (rig, owned): (&mut R, &Owned),
    dir: &Path,
    pattern: (&Shape, u64),
    cycle: (&str, u64),
    tenure: Tenure<'_, 'a, R::Disk>,
    requested: impl FnMut() -> bool,
    clocks: (impl FnMut() -> Option<u64>, impl FnMut() -> bool, u64),
) -> Result<OwnerFile, Cut> {
    match owned.clocks.shipped() {
        true => {
            let mut clocked = Clocked::over(rig, &owned.clocks);
            serve(&mut clocked, dir, pattern, cycle, tenure, requested, clocks)
        }
        false => serve(rig, dir, pattern, cycle, tenure, requested, clocks),
    }
}

/// `owning` is the clock of the owner of start `ordinal`: the words of `var`, held to the state directory's
/// mark ([`held`]), over the clocks that `hosted` makes for the provider. Under the shipped provider the owner
/// reads its own reader once, ahead of its first write, and then lodges the mark ([`entered`]).
///
/// # Errors
///
/// `owning` returns the errors of [`words`] and of [`entered`], and the clock's name with [`WORDS`] and the
/// reader's cause where the shipped provider does not open or its reading is not trusted.
pub(crate) fn owning(
    var: Var<'_>,
    exercise: &Exercise,
    ordinal: u64,
    hosted: impl FnOnce(Provider) -> Result<Hosted, String>,
) -> Result<Rc<Owned>, String> {
    let words = words(var, exercise.keys)?;
    let dir = exercise.base.state.as_path();
    held(words.provider, dir, Some(ordinal))?;
    let untrusted = |cause: &str| {
        let rule = format!(
            "a provider whose reading ahead of the owner's first write is trusted: the reader gave {cause}"
        );
        refused(VARIABLE, &rule)
    };
    let hosted = hosted(words.provider).map_err(|why| untrusted(&why))?;
    let owned = Owned::over(hosted, words.lifetime);
    if let Some(Said::Untrusted(cause)) = owned.read() {
        return Err(untrusted(&cause));
    }
    entered(words.provider, dir, ordinal)?;
    Ok(Rc::new(owned))
}

/// `starting` is what a start of the cell's own owner hands its unit of the clock: the words of `var`, held to
/// the mark of `state`, the state directory the start holds ([`held`]). A lifetime's key is held to the key count
/// `var` names, which the start's own read of its exercise admitted, or to the pattern's default count.
///
/// # Errors
///
/// `starting` returns the errors of [`words`] and of [`held`].
pub(crate) fn starting(var: Var<'_>, state: &Path) -> Result<Vec<(String, String)>, String> {
    let keys = Reader(var).number("KEYS").unwrap_or(DEFAULT_KEYS);
    let words = words(var, keys)?;
    held(words.provider, state, None)?;
    Ok(words.passed())
}

/// A reader of the shipped provider for a `fill` or a `check`: each call gives the earliest and the latest bound
/// of one trusted reading in nanoseconds, and `None` where the provider does not open or the reading is not
/// trusted. The provider opens at the first call.
pub(crate) fn provider_now() -> impl Fn() -> Option<(u64, u64)> {
    let reader = RefCell::new(None::<Option<Box<dyn PhysicalClock>>>);
    move || {
        let mut reader = reader.borrow_mut();
        let opened = reader.get_or_insert_with(|| super::binding::segment(&|| false).ok());
        let reading = opened.as_mut()?.read();
        matches!(reading.trust, Trust::Trusted).then_some((reading.earliest, reading.latest))
    }
}

/// The earliest and the latest bound of one trusted reading of the provider, in nanoseconds; none for a reading that
/// was not trusted.
type Bounds = Option<(u64, u64)>;

type Now<'n> = &'n dyn Fn() -> Bounds;

/// What the lifetime record `cell-lifetime.<ordinal>` states of the key's last acknowledged fill: the end of its
/// life by the run's clock, between the earliest bound of the fill's reading ahead of the act and the latest
/// bound of its reading behind the acknowledgment, each with the lifetime added. A bound is `None` where the
/// fill's reading was not trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Lived {
    lifetime: Lifetime,
    version: u64,
    end_earliest_ns: Option<u64>,
    end_latest_ns: Option<u64>,
}

fn lived_value(base: &Base, ordinal: u64, lived: &Lived) -> Value {
    json!({
        "form": LIVED_FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "key": lived.lifetime.key,
        "version": lived.version,
        "seconds": lived.lifetime.seconds,
        "end_earliest_ns": lived.end_earliest_ns,
        "end_latest_ns": lived.end_latest_ns,
    })
}

/// The latest lifetime record at or below start `last`, read whole: the line is the one [`lived_value`] builds
/// from the members it states.
fn lived_at(dir: &Path, base: &Base, last: u64) -> Result<Lived, String> {
    let unread = |error: std::io::Error| format!("the lifetime records: {:?}", error.kind());
    let starts = ordinals(dir, LIVED).map_err(unread)?;
    let ordinal = starts.into_iter().filter(|start| *start <= last).max();
    let ordinal = ordinal
        .ok_or("no lifetime record of the cycle stands: no fill stated the key's lifetime")?;
    let name = record_name(LIVED, ordinal);
    let value =
        exercise::held(dir, LIVED, ordinal, base)?.ok_or(format!("{name} stands nowhere"))?;
    let number = |member: &str| value.get(member).and_then(Value::as_u64);
    let bound = |member: &str| match value.get(member)? {
        Value::Null => Some(None),
        bound => bound.as_u64().map(Some),
    };
    let read = || {
        Some(Lived {
            lifetime: Lifetime {
                key: number("key")?,
                seconds: number("seconds")?,
            },
            version: number("version")?,
            end_earliest_ns: bound("end_earliest_ns")?,
            end_latest_ns: bound("end_latest_ns")?,
        })
    };
    read()
        .filter(|lived| lived_value(base, ordinal, lived) == value)
        .ok_or(format!("{name} is no lifetime record"))
}

/// A fill's connection under a lifetime: behind the owner's acknowledgment of each fill of the key it publishes
/// the lifetime record, with the end its two readings of the provider `now` around that act give.
pub(crate) struct Filling<'n, C> {
    call: C,
    lived: Option<(Lifetime, std::path::PathBuf, Base, u64)>,
    now: Now<'n>,
}

impl<C: Call> Call for Filling<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let named = |(lifetime, ..): &&(Lifetime, _, _, _)| {
            request.op == Op::Fill && request.key == lifetime.key
        };
        let Some((lifetime, dir, base, ordinal)) = self.lived.as_ref().filter(named) else {
            return self.call.call(request);
        };
        let life = lifetime.seconds.checked_mul(1_000_000_000);
        let end = |read: Option<u64>| {
            read.zip(life)
                .and_then(|(read, life)| read.checked_add(life))
        };
        let sent = (self.now)();
        let reply = self.call.call(request)?;
        if reply.replied == Replied::Acked {
            let acked = (self.now)();
            let lived = Lived {
                lifetime: *lifetime,
                version: request.version,
                end_earliest_ns: end(sent.map(|(earliest, _)| earliest)),
                end_latest_ns: end(acked.map(|(_, latest)| latest)),
            };
            let line = format!("{}\n", lived_value(base, *ordinal, &lived));
            state::publish(dir, &record_name(LIVED, *ordinal), line.as_bytes())
                .map_err(|error| format!("the lifetime record: {:?}", error.kind()))?;
        }
        Ok(reply)
    }

    #[cfg(test)]
    fn refused_as(&self) -> Option<&str> {
        self.call.refused_as()
    }
}

/// `filling` puts two acts ahead of `connect`, the seam that gives a fill its connection: the fill's clock word is
/// held to the open record it admitted ([`held_to`]), and a lifetime is held to a key whose last act of the pattern
/// is a fill, behind a fixture owner's record. A refusal sets `faulted`, for which the caller exits 2. `now` reads
/// the provider around each fill of the key.
pub(crate) fn filling<'a, C: Call + 'a>(
    words: Words,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String> + 'a,
    (faulted, now): (&'a Cell<bool>, Now<'a>),
) -> impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<Filling<'a, C>, String> + 'a {
    move |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        let lived = held_to(words.provider, opening).and_then(|()| {
            let Some(lifetime) = words.lifetime else {
                return Ok(None);
            };
            let last = pattern.steps().filter(|act| act.key == lifetime.key).last();
            let filled = last.is_some_and(|act| act.op == Op::Fill);
            if !filled || opening.composition != Composition::Fixture {
                let rule = "a key whose last act of the pattern is a fill, behind a fixture owner's open record";
                return Err(refused(LIFETIME, rule));
            }
            let ordinal = last_start(dir)
                .map_err(|error| format!("the state directory: {:?}", error.kind()))?;
            Ok(Some((lifetime, dir.to_owned(), base.clone(), ordinal)))
        });
        let lived = lived.map_err(|reason| {
            faulted.set(true);
            format!("{reason}\n{USAGE}")
        })?;
        connect(exercise, pattern, opening).map(|call| Filling { call, lived, now })
    }
}

/// `held_last` holds `provider` to the open record of the state directory's last start ([`held_to`]), where that
/// record reads. A directory whose last start or whose record does not read is the command's own to refuse.
///
/// # Errors
///
/// As [`held_to`].
pub(crate) fn held_last(provider: Provider, exercise: &Exercise) -> Result<(), String> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let last = last_start(dir).ok();
    match last.and_then(|last| opening(dir, last, &any_launch).ok().flatten()) {
        Some((open, _)) => held_to(provider, &open),
        None => Ok(()),
    }
}

/// The words one `check` reads beside the cell's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Checking {
    pub(crate) words: Words,
    /// [`RESTART`] names the restart under the host's own clock.
    restart: bool,
    /// The exercise's word names `volume-in-service`, which asks the restart's judgment, both sides' hosts and a
    /// lifetime.
    in_service: bool,
}

impl Checking {
    /// Whether the check holds the cell's report back and judges behind it.
    pub(crate) fn judges(&self) -> bool {
        self.restart || self.in_service || self.words.lifetime.is_some()
    }
}

/// `checking` reads the words of a `check` of `exercise`; `held` says that the command's words arm a hold.
///
/// # Errors
///
/// `checking` returns the errors of [`words`] and of [`restart`], the variable's name for an exercise's word
/// other than `volume-in-service`, and [`RESTART`]'s name where one of the three words stands beside an event
/// or a hold.
pub(crate) fn checking(var: Var<'_>, exercise: &Exercise, held: bool) -> Result<Checking, String> {
    let words = words(var, exercise.keys)?;
    let restart = restart(var)?;
    let in_service = match Reader(var).set(commands::EXERCISE)? {
        None => false,
        Some(word) if word == commands::IN_SERVICE => true,
        Some(word) => {
            let rule = "unset, or volume-in-service";
            return Err(Reader::refused(commands::EXERCISE, &word, rule));
        }
    };
    let checking = Checking {
        words,
        restart,
        in_service,
    };
    if checking.judges() && (held || exercise.event != Event::Plain) {
        let rule = "a restart, an exercise and a lifetime are judged by a check with no event and no instant";
        return Err(refused(RESTART, rule));
    }
    Ok(checking)
}

/// `agreeing` holds the clock word of a `check` to the open record it admitted ahead of `connect` ([`held_to`]).
/// A refusal sets `faulted`, for which the caller exits 2.
pub(crate) fn agreeing<'a, C: Call + 'a>(
    provider: Provider,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String> + 'a,
    faulted: &'a Cell<bool>,
) -> impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String> + 'a {
    move |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        held_to(provider, opening).map_err(|reason| {
            faulted.set(true);
            format!("{reason}\n{USAGE}")
        })?;
        connect(exercise, pattern, opening)
    }
}

const NOT_STATED: &str = "not stated";

/// What a judging check read ahead of its connection: the open it judges, the clock of each attach of the cycle,
/// and the lifetime record.
struct Judged {
    open: Opening,
    /// One entry for each start at or below the judged one that left an accepted open record: its ordinal, the
    /// clock objects of its open and its end record, its count of untrusted publications and its host.
    attaches: Vec<Value>,
    /// An attach of the cycle ran under a made clock.
    made: bool,
    /// An open or an end record of the cycle states a reading that is not trusted, or a publication whose reading
    /// was not.
    untrusted: bool,
    /// An open record of the cycle states no host.
    unhosted: bool,
    lived: Option<Lived>,
}

fn trusted(clock: &Clock) -> bool {
    matches!(clock, Clock::Segment(Said::Trusted, _))
}

impl Judged {
    fn read(checking: &Checking, exercise: &Exercise, open: &Opening) -> Result<Self, String> {
        let (base, dir) = (&exercise.base, exercise.base.state.as_path());
        let any_launch = Base {
            launch: None,
            ..base.clone()
        };
        let unread = |error: std::io::Error| format!("the state directory: {:?}", error.kind());
        let last = last_start(dir).map_err(unread)?;
        let mut starts = ordinals(dir, "open").map_err(unread)?;
        starts.retain(|start| *start <= last);
        starts.sort_unstable();
        let (mut attaches, mut made, mut untrusted, mut unhosted) =
            (Vec::new(), false, false, false);
        for ordinal in starts {
            let name = record_name("open", ordinal);
            let gone = || format!("{name} left its name behind the listing");
            let (earlier, _) = opening(dir, ordinal, &any_launch)?.ok_or_else(gone)?;
            if earlier.open == Opened::Refused {
                continue;
            }
            let record = exercise::held(dir, "open", ordinal, &any_launch)?.ok_or_else(gone)?;
            let host = record.get("host").filter(|host| host.is_object());
            unhosted |= host.is_none();
            let fixture = earlier.composition == Composition::Fixture;
            let ended = match exercise::held(dir, "end", ordinal, base)? {
                Some(end) if fixture => {
                    let stated = Stated::read(&end).ok_or(format!(
                        "{} states no clock that reads",
                        record_name("end", ordinal)
                    ))?;
                    Some(stated.unwrap_or(Stated {
                        clock: Clock::Scripted,
                        untrusted: None,
                    }))
                }
                _ => None,
            };
            let end = ended.as_ref().map(|ended| &ended.clock);
            made |= earlier.clock == Clock::Scripted || end == Some(&Clock::Scripted);
            untrusted |= !trusted(&earlier.clock)
                || ended
                    .as_ref()
                    .is_some_and(|ended| !trusted(&ended.clock) || ended.untrusted != Some(0));
            attaches.push(json!({
                "ordinal": ordinal,
                "open": clock_object(&earlier.clock),
                "end": end.map(clock_object),
                "untrusted_publishes": ended.and_then(|ended| ended.untrusted),
                "host": host.cloned().unwrap_or_else(|| NOT_STATED.into()),
            }));
        }
        let lived = match checking.words.lifetime {
            None => None,
            Some(lifetime) => {
                let lived = lived_at(dir, base, last).map_err(|why| {
                    refused(LIFETIME, &format!("the lifetime the fill stated: {why}"))
                })?;
                if lived.lifetime != lifetime || open.composition != Composition::Fixture {
                    let rule = "the key and the seconds that the fill's lifetime record states, behind a fixture \
                                owner's open record";
                    return Err(refused(LIFETIME, rule));
                }
                Some(lived)
            }
        };
        Ok(Self {
            open: open.clone(),
            attaches,
            made,
            untrusted,
            unhosted,
            lived,
        })
    }
}

/// What a judging check saw of its own requests.
#[derive(Default)]
struct Watch {
    read: std::collections::HashSet<u64>,
    /// The keys whose first read answered a hit.
    hits: std::collections::HashSet<u64>,
    /// This check sent a fill: a key was written again behind the open.
    rewritten: bool,
    /// The lifetime key's first read: the provider's reading ahead of the request and behind the reply, and what
    /// the read found.
    lived: Option<(Bounds, Bounds, &'static str)>,
}

struct Watched<'w, C> {
    call: C,
    pattern: Pattern,
    lived: Option<Lived>,
    watch: &'w RefCell<Watch>,
    now: Now<'w>,
}

impl<C: Call> Call for Watched<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let first = request.op == Op::Get && !self.watch.borrow().read.contains(&request.key);
        let lived =
            (self.lived.as_ref()).filter(|lived| first && lived.lifetime.key == request.key);
        let sent = lived.and_then(|_| (self.now)());
        let reply = self.call.call(request)?;
        let mut watch = self.watch.borrow_mut();
        if request.op == Op::Fill {
            watch.rewritten = true;
        }
        if first {
            watch.read.insert(request.key);
            if matches!(reply.replied, Replied::Hit { .. }) {
                watch.hits.insert(request.key);
            }
        }
        if let Some(lived) = lived {
            let found = match &reply.replied {
                Replied::Hit {
                    version,
                    bytes,
                    judged_error: false,
                    ..
                } if *version == lived.version
                    && self.pattern.intact(request.key, *version, bytes) =>
                {
                    "bytes"
                }
                Replied::Miss => "miss",
                _ => "other",
            };
            watch.lived = Some((sent, (self.now)(), found));
        }
        Ok(reply)
    }

    #[cfg(test)]
    fn refused_as(&self) -> Option<&str> {
        self.call.refused_as()
    }
}

fn failed(why: &str) -> i32 {
    commands::told(format_args!("{why}"));
    1
}

/// The first fact that keeps the cycle from counting as a restart under the host's own clock, over `alive` keys
/// whose last ledger line ahead of the check is a fill; `rewritten` says that the ledger holds a row under the
/// judged open's session or that the check wrote a key again. `hosted` asks each open record's host.
fn restart_fact(
    judged: &Judged,
    alive: u64,
    rewritten: bool,
    hosted: bool,
) -> Option<&'static str> {
    let load = match &judged.open.clock {
        Clock::Segment(_, Some(load)) => Some(load),
        _ => None,
    };
    if judged.made {
        Some("check:made-clock")
    } else if judged.untrusted {
        Some("check:clock-untrusted")
    } else if hosted && judged.unhosted {
        Some("check:host-unstated")
    } else if judged.open.open != Opened::Warm {
        Some("check:open-not-warm")
    } else if load.is_none_or(|load| load.installed < alive) {
        Some("check:load-short")
    } else if rewritten {
        Some("check:key-rewritten")
    } else {
        None
    }
}

/// On which side of its end the lifetime key's first read stood, and the member `lifetime` of RESULT: the key,
/// the end by the run's clock as the fill's record states it, the check's reading around the read, the side and
/// what the read found.
fn lifetime_read(lived: &Lived, watch: &Watch) -> ((&'static str, &'static str), Value) {
    let (sent, received, found) = watch.lived.unwrap_or((None, None, "other"));
    let ahead = (received.zip(lived.end_earliest_ns))
        .is_some_and(|((_, latest), end)| latest.saturating_add(END_SLACK_NS) <= end);
    let behind = (sent.zip(lived.end_latest_ns))
        .is_some_and(|((earliest, _), end)| earliest >= end.saturating_add(END_SLACK_NS));
    let read = match (ahead, behind) {
        (true, _) => "ahead",
        (_, true) => "behind",
        _ => "at",
    };
    let stated = json!({
        "key": lived.lifetime.key,
        "version": lived.version,
        "seconds": lived.lifetime.seconds,
        "end_earliest_ns": lived.end_earliest_ns,
        "end_latest_ns": lived.end_latest_ns,
        "read_earliest_ns": sent.map(|(earliest, _)| earliest),
        "read_latest_ns": received.map(|(_, latest)| latest),
        "read": read,
        "found": found,
    });
    ((read, found), stated)
}

/// `judge` adds the members `restart` and `lifetime` to `result`, the cell's RESULT, and where that result passes
/// turns it into no pass under the first fact that holds. Where the cell's verdict fails rule 3 for the lifetime
/// key alone, read behind its end, it names that end in place of the rule.
fn judge(
    checking: &Checking,
    judged: &Judged,
    rows: &[super::ledger::Line],
    watch: &Watch,
    result: &mut Value,
) {
    let mut last = std::collections::HashMap::new();
    for line in rows {
        last.insert(line.key, line.op);
    }
    let alive = |key: &u64| last.get(key) == Some(&Op::Fill);
    let count = last.keys().filter(|key| alive(key)).count() as u64;
    let rowed = (rows.iter()).any(|line| Some(line.session) == judged.open.session);
    let strict = checking.restart || checking.in_service;
    let rewritten = rowed || watch.rewritten;
    let restart = strict.then(|| restart_fact(judged, count, rewritten, checking.in_service));
    if strict {
        let load = judged.open.clock.members().map(|(_, load)| load);
        result["restart"] = json!({
            "clock": clock_object(&judged.open.clock),
            "attaches": judged.attaches,
            "load": load,
            "alive": count,
            "shows": judged.made.then_some("an open under a made clock"),
        });
    }
    let lifetime = judged.lived.as_ref().map(|lived| {
        let (stood, stated) = lifetime_read(lived, watch);
        result["lifetime"] = stated;
        (stood, lived.lifetime.key)
    });
    let kept = lifetime.map(|(stood, _)| stood);
    let fact = if result["ok"] == Value::Bool(true) {
        let lost = kept.and_then(|stood| match stood {
            ("ahead", "bytes") | ("behind", "miss") => None,
            ("ahead", _) => Some("check:lifetime-lost"),
            ("behind", _) => Some("check:lifetime-outlived"),
            _ => Some("check:lifetime-at-end"),
        });
        let asked = checking
            .in_service
            .then_some(kept)
            .and_then(|kept| match kept {
                None => Some("check:lifetime-unstated"),
                Some(("ahead", "bytes")) => None,
                Some(_) => Some("check:lifetime-ended"),
            });
        restart.flatten().or(lost).or(asked)
    } else {
        let ended = lifetime.filter(|(stood, key)| {
            let mut others = last.keys().filter(|other| alive(other) && *other != key);
            *stood == ("behind", "miss") && others.all(|other| watch.hits.contains(other))
        });
        ended
            .filter(|_| result["reason_code"] == "check:3")
            .map(|_| "check:lifetime-ended")
    };
    if let Some(fact) = fact {
        (result["ok"], result["reason_code"]) = (false.into(), fact.into());
        if let Some(members) = result.as_object_mut() {
            members.remove("order");
        }
    }
}

/// `checked` runs the cell's check with its report and its lines held back, judges the cycle behind the cell's
/// verdict by the words of `checking`, publishes the report with the result it prints, under the ledger's lock,
/// and then writes `RESULT` and `CLOCK` to `out`. `now` reads the provider around the lifetime key's read.
/// At its connection it holds the open it judges as the cell's own check does ([`super::holds::plainly`]): a
/// cycle that holds a hold record by then, and an open that asks for the held check, end it with exit 2 ahead
/// of any request.
pub(crate) fn checked<C: Call>(
    var: Var<'_>,
    checking: &Checking,
    mut exercise: Exercise,
    (owner, seen): (u32, &Seen),
    (listening, connect): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    (clock, now): (&mut dyn FnMut() -> Option<u64>, Now<'_>),
    out: &mut impl Write,
) -> i32 {
    let _said = super::said::Deferred::begin();
    let configured = outside_state(&exercise.base.state, &inputs(&exercise));
    let held = match configured.and_then(|()| state_held(&exercise.base.state, owner)) {
        Ok(held) => held,
        Err(reason) => return commands::usage(&reason),
    };
    exercise.base.state = pinned(&held);
    let dir = exercise.base.state.as_path();
    if let Err(reason) = commands::formless(dir) {
        return commands::usage(&reason);
    }
    let standing = last_start(dir).map(|last| record_name("check", last));
    let standing = standing.and_then(|name| match std::fs::symlink_metadata(dir.join(&name)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        entry => entry.map(|_| Some(name)),
    });
    match standing {
        Ok(None) => {}
        Ok(Some(name)) => {
            return commands::usage(&format!("{name} stands: a start is checked once"));
        }
        Err(error) => {
            return commands::usage(&format!("the check report: {:?}", error.kind()));
        }
    }
    let (faulted, noted) = (Cell::new(false), RefCell::new(None));
    let watch = RefCell::new(Watch::default());
    let watched = |exercise: &Exercise, pattern: &Pattern, opening: &Opening| {
        let judged = super::holds::plainly(var, exercise, opening)
            .and_then(|()| held_to(checking.words.provider, opening))
            .and_then(|()| Judged::read(checking, exercise, opening));
        let judged = judged.map_err(|reason| {
            faulted.set(true);
            format!("{reason}\n{USAGE}")
        })?;
        let lived = judged.lived.clone();
        *noted.borrow_mut() = Some(judged);
        connect(exercise, pattern, opening).map(|call| Watched {
            call,
            pattern: pattern.clone(),
            lived,
            watch: &watch,
            now,
        })
    };
    let (mut report, mut kept, mut cell) = (None, None::<(Ledger, Book)>, Vec::new());
    let mut publisher = |_: &Path, _: &str, bytes: &[u8], _: Put| {
        report = Some(bytes.to_vec());
        Ok(())
    };
    let publish: Publish<'_> = &mut publisher;
    let seam = Seam::keeping(publish, &mut kept);
    let seams = (listening, watched);
    let exit = commands::checked(&exercise, seen, seams, clock, &mut cell, seam);
    if exit != 0 {
        return match faulted.get() {
            true => 2,
            false => exit,
        };
    }
    let read = report
        .as_deref()
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        .and_then(|report| Some((report["ordinal"].as_u64()?, report)));
    let clock_line = std::str::from_utf8(&cell).ok().and_then(|text| {
        let mut lines = text.lines().filter_map(|line| line.strip_prefix("CLOCK "));
        lines.next().filter(|_| lines.next().is_none())
    });
    let (Some((ordinal, mut report)), Some(clock_line)) = (read, clock_line) else {
        return failed("the cell's check left no report and CLOCK line to judge");
    };
    if let Some(judged) = noted.take() {
        let rows = kept.as_ref().map_or(&[][..], |(ledger, _)| &ledger.lines);
        judge(
            checking,
            &judged,
            rows,
            &watch.borrow(),
            &mut report["result"],
        );
    }
    let name = record_name("check", ordinal);
    if let Err(error) = state::lodged_first(dir, &name, format!("{report}\n").as_bytes()) {
        return failed(&format!("the check report: {:?}", error.kind()));
    }
    let written = tagged(out, "RESULT", &report["result"].to_string())
        .and_then(|()| tagged(out, "CLOCK", clock_line));
    drop(kept);
    drop(held);
    match written {
        Ok(()) => 0,
        Err(error) => failed(&format!("standard output: {:?}", error.kind())),
    }
}
