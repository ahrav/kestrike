//! The check of a planned handoff. On the second host it judges the first tenure behind the transfer against the former's
//! three records, which the caller copied into one directory: its open record, its ledger and its record of the handoff.
//! In the sibling, whose former still serves, it judges the first host's own first tenure against the whole of its own
//! ledger. Behind a refused transfer it judges that host's first warm start against its own ledger up to the boundary. No
//! other host, arm and outcome has a membership of its own.
//!
//! It exits 0 behind `RESULT`, whatever the verdict, 2 for a word or a record it cannot take, and 1 where the cycle gives
//! no result. It takes no boundary of a takeover, no pending stream and no fence: the former ended by itself and clean.
//! It lets the ledger go ahead of that line.
//!
//! `RESULT` has the six members of the gated check, with both spans null, and on the second host `inherited` in the form
//! of a takeover's check. The report `cell-check.<ordinal>` holds that result, and beside it `inside`, the count of the
//! ledger's rows up to the boundary, and `membership`, every key that broke the rule. `inside` is null behind a refused
//! open, where no key was read.
//!
//! AHEAD-OF-REFILL: a second host on which a `fill` connected gives no result, since that host's own value can stand in the
//! place of the former's. The check looks for that `fill`'s records ahead of its first read and again behind its last.
//!
//! THIS-CYCLE: the peer's three records are of this run and cycle and of one start, and the store that this host started
//! over is the one that the former left, file for file. A session does not tell two cycles apart, since the first tenure of
//! each has the same one.
//!
//! SAME-PATTERN: the lengths and the bytes that a key owes come from the workload of the cycle's `fill`, and the rows from
//! the ledger as `handoff` read it up to the boundary. On the second host a digest in the former's record holds each. On
//! the first the `fill`'s own record holds the workload, and behind a fault the digest holds the ledger. A digest shows that
//! both readings are of the same bytes, and not that these were right.

use std::io::{ErrorKind, Write};
use std::path::Path;

use serde_json::{Value, json};

use super::super::super::cell::binding::Host;
use super::super::super::cell::boundary::BOUNDARY;
use super::super::super::cell::channel::Call;
use super::super::super::cell::commands::{self, PATTERN, Var, last_open, own_euid, pinned};
use super::super::super::cell::exercise::{Exercise, opening, record_name};
use super::super::super::cell::inputs::{Base, Reader};
use super::super::super::cell::ledger::{Book, LEDGER, Ledger};
use super::super::super::cell::measure::tagged;
use super::super::super::cell::owner::Opened;
use super::super::super::cell::pattern::Pattern;
use super::super::super::cell::rules::{Arm, Event, Opening};
use super::super::super::cell::state;
use super::super::super::cell::tools::{Printed, sha256_of};
use super::super::commands::usage;
use super::super::hold::tenures;
use super::super::instants::recorded;
use super::commands::{Cut, printed};
use super::faults::Instant;
use super::membership::Membership;
use super::records::{HANDOFF, Handoff, Row, rows_sha256};
use super::resolve::faulted;
use super::standby;

/// The short name of the variable that names a cell's event.
const EVENT: &str = "EVENT";

/// The place in `ledger` of the boundary of `handoff`, or `None` where the ledger lacks that row of that tenure or holds
/// other rows ahead of it than the command read.
fn placed(ledger: &Ledger, handoff: &Handoff) -> Option<usize> {
    let at = usize::try_from(handoff.boundary.seq).ok()?;
    let row = ledger.lines.get(at)?;
    let whole = (handoff.left.as_ref())
        .is_some_and(|left| left.ledger_sha256 == rows_sha256(ledger, at + 1));
    (whole && row.session == handoff.of.session && Row::from(row) == handoff.boundary).then_some(at)
}

/// The former's record of its handoff beside its open record at `former`, with the ordinal of that start.
///
/// # Errors
///
/// A path of another form than an open record's, and a record that is absent, does not read or is of another cycle.
pub(super) fn handed(former: &Path, base: &Base) -> Result<(u64, Handoff), String> {
    let dir = former.parent().ok_or("the peer's open record")?;
    let started = former.file_name().and_then(|name| name.to_str());
    let started = started.and_then(|name| name.strip_prefix("cell-open.")?.parse().ok());
    let started = started.ok_or("the peer's open record is not named cell-open.<ordinal>")?;
    let handoff = recorded::<Handoff>(dir, HANDOFF, started, base)?;
    let absent = || {
        let name = record_name(HANDOFF, started);
        format!("{name} is absent beside the peer's open")
    };
    Ok((started, handoff.ok_or_else(absent)?))
}

/// `inherited` holds the former's records at `former` to this run and cycle, to one another, to the record of this host's
/// start `ordinal` (THIS-CYCLE) and to this host's workload of the digest `workload` (SAME-PATTERN), and returns the
/// boundary's place in the former's ledger.
///
/// # Errors
///
/// A record that does not read or is of another cycle, and the disagreement of two.
fn inherited(
    (base, ordinal, open): (&Base, u64, &Opening),
    former: &Path,
    (peer, ledger): (&Opening, &Ledger),
    workload: &str,
) -> Result<usize, String> {
    let (started, handoff) = handed(former, base)?;
    let dir = former.parent().ok_or("the peer's open record")?;
    let read = opening(dir, started, base)?;
    if read.map(|(open, _)| open).as_ref() != Some(peer) {
        return Err("the peer's open record changed while it was read".to_owned());
    }
    let name = record_name(HANDOFF, started);
    let own = standby::stated(base, ordinal, open)?;
    let session = own.former.map(|former| former.session);
    if session != peer.session || Some(handoff.of.session) != session {
        return Err("the peer's records name another tenure than this start's former".to_owned());
    }
    let left = (handoff.left.as_ref()).ok_or_else(|| format!("{name} states no end"))?;
    if left.store != own.carried {
        return Err(format!(
            "{name} lists another store than this host started over"
        ));
    }
    if left.workload_sha256 != workload {
        return Err(format!("{name} names another workload than this host's"));
    }
    let at = placed(ledger, &handoff).filter(|_| handoff.standby == own.instance);
    at.ok_or_else(|| {
        format!("{name} names other rows than the peer's ledger holds, or another standby than this host")
    })
}

/// Whether an entry stands at `name` in the state directory `dir`.
///
/// # Errors
///
/// 2 where the look fails.
fn stands(dir: &Path, name: &str) -> Result<bool, Cut> {
    match dir.join(name).symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err((2, format!("{name}: {:?}", error.kind()))),
    }
}

/// `unfilled` finds no record of a `fill` in the state directory `dir` of the second host (AHEAD-OF-REFILL).
///
/// # Errors
///
/// 1 where one stands, and 2 where the look for it fails.
pub(super) fn unfilled(dir: &Path) -> Result<(), Cut> {
    for name in [PATTERN, LEDGER] {
        if stands(dir, name)? {
            let why = "stands on the second host: a fill connected beside this check or ahead";
            return Err((1, format!("{name} {why}")));
        }
    }
    Ok(())
}

/// How the check reaches the owner: [`commands::remote`], or a case's own.
pub(super) type Connect<'c> =
    &'c dyn Fn(&Exercise, &Pattern, &Opening) -> Result<Box<dyn Call>, String>;

/// The text of the check's `RESULT`, behind its report, with the ledger let go.
pub(super) fn judged(exercise: &Exercise, owner: u32, connect: Connect<'_>) -> Result<String, Cut> {
    let (refused, unmet) = (|why: String| (2, why), |why: String| (1, why));
    let held = commands::state_held(&exercise.base.state, owner).map_err(refused)?;
    let mut exercise = exercise.clone();
    exercise.base.state = pinned(&held);
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let workload = commands::admitted_workload(&exercise).map_err(refused)?;
    let (pattern, _) = exercise.shaped(&workload, None).map_err(refused)?;
    // The cell's reader takes a peer beside a takeover's boundary alone, so it reads this host's open as a plain one.
    let plain = Exercise {
        event: Event::Plain,
        peer: None,
        ..exercise.clone()
    };
    let (ordinal, open) = last_open(&plain, &workload).map_err(refused)?;
    let faulted = faulted(base, ordinal).map_err(refused)?;
    let peered = exercise.peer.is_some();
    let admitted = match (exercise.arm, peered, &faulted) {
        (Arm::Event, true, None) | (Arm::Control, false, None) => true,
        (Arm::Event, false, Some((_, fault))) => *fault == Instant::Refused,
        _ => false,
    };
    if !admitted {
        let why = "the event arm judges the second host by the peer's two records, and the first one behind its own \
                   refused transfer with none. The control arm judges the first host with no handoff behind it";
        return Err(refused(why.to_owned()));
    }

    let peered = commands::peer(&exercise).map_err(refused)?;
    let (rows, inside, _held) = match (peered, &exercise.peer) {
        (Some(((peer, ledger), _)), Some((path, _))) => {
            unfilled(dir)?;
            let last = match open.open {
                Opened::Refused => 0,
                _ => {
                    let digest = sha256_of(&workload);
                    inherited((base, ordinal, &open), path, (&peer, &ledger), &digest)
                        .map_err(refused)?
                }
            };
            (ledger.lines, last + 1, None)
        }
        _ => {
            let second = record_name(standby::KIND, ordinal);
            if stands(dir, &second)? {
                let why = "stands: the second host is judged by its former's ledger alone";
                return Err(refused(format!("{second} {why}")));
            }
            let own = Book::open(dir, &exercise.header()).map_err(refused)?;
            let (ledger, book) = own.ok_or_else(|| unmet("the cycle has no ledger".to_owned()))?;
            let (_, filled) = commands::patterned(&exercise, &workload).map_err(refused)?;
            if !filled {
                return Err(refused("the cycle has no record of its fill".to_owned()));
            }
            let inside = match faulted {
                None => {
                    let earlier = tenures(dir, ordinal).map_err(refused)?;
                    if open.open == Opened::Warm || !earlier.is_empty() {
                        let why = "is no first tenure of the cycle";
                        return Err(refused(format!("start {ordinal} {why}")));
                    }
                    ledger.lines.len()
                }
                // This host's faulted tenure ended at the boundary, and its own bump is the one of a first start behind.
                Some((handoff, _)) => {
                    let first = (Opened::Warm, handoff.of.session.checked_add(2));
                    if open.open != Opened::Refused && (open.open, open.session) != first {
                        let why = "is not the first warm start behind the fault of start";
                        let why = format!("start {ordinal} {why} {}", handoff.of.ordinal);
                        return Err(refused(why));
                    }
                    let at = placed(&ledger, &handoff);
                    1 + at
                        .ok_or_else(|| refused("the ledger lacks the boundary's rows".to_owned()))?
                }
            };
            (ledger.lines, inside, Some(book))
        }
    };
    let read = match open.open {
        Opened::Refused => Membership::default(),
        _ => {
            let mut call = connect(&exercise, &pattern, &open).map_err(unmet)?;
            Membership::read(&pattern, &rows[..inside], &mut *call).map_err(unmet)?
        }
    };
    if exercise.peer.is_some() {
        unfilled(dir)?;
    }
    let rules = [
        (open.open == Opened::Refused, "check:open"),
        (!read.altered.is_empty(), "check:altered"),
        (!read.kept.is_empty(), "check:kept"),
        (!read.missed.is_empty(), "check:missed-fill"),
        (rows.len() > inside, "check:late-row"),
    ];
    let failed = rules.into_iter().find(|(fails, _)| *fails);
    let code = failed.map_or(open.reason_code.as_str(), |(_, code)| code);
    let mut result = json!({
        "ok": failed.is_none(),
        "open": open.open.word(),
        "reason_code": code,
        "format_version": open.format_version.to_string(),
        "first_hit_ms": null,
        "refill_s": null,
    });
    let missed = read.missed.len() as u64;
    if exercise.peer.is_some() && open.open != Opened::Refused {
        result["inherited"] = json!({
            "owed": read.held + missed + read.altered.len() as u64,
            "hit": read.held,
            "missed": read.missed,
            "excused": [],
        });
    }
    let report = commands::check_report(&exercise, ordinal, &result, missed);
    let mut report: Value = serde_json::from_str(&report).expect("the report is one JSON object");
    // Behind a refused open no key was read against any row.
    let counted = (open.open != Opened::Refused).then_some(inside);
    (report["inside"], report["membership"]) = (json!(counted), json!(read));
    let name = record_name("check", ordinal);
    state::publish(dir, &name, format!("{report}\n").as_bytes())
        .map_err(|error| unmet(format!("the check report: {:?}", error.kind())))?;
    Ok(result.to_string())
}

/// `check` runs [`judged`] for the state directory of `owner` and prints its line.
pub(super) fn check(
    exercise: &Exercise,
    owner: u32,
    connect: Connect<'_>,
    out: &mut impl Write,
) -> i32 {
    printed(out, "RESULT", judged(exercise, owner, connect))
}

/// The connection of a command, over the owner's socket.
pub(super) fn remote(
    exercise: &Exercise,
    pattern: &Pattern,
    open: &Opening,
) -> Result<Box<dyn Call>, String> {
    Ok(Box::new(commands::remote(exercise, pattern, open)?))
}

/// `worded` hands `read` the variables of the check. The cell's reader takes the peer's records beside the event
/// `successor` alone, so a set of variables that names them reads as that event's here.
///
/// # Errors
///
/// The refusal of `read`, and a word for an event or for a takeover's boundary, which this check takes from no caller.
pub(super) fn worded<T>(
    var: Var<'_>,
    read: impl FnOnce(Var<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let reader = Reader(var);
    for short in [EVENT, BOUNDARY] {
        if let Some(word) = reader.set(short)?.filter(|word| !word.is_empty()) {
            let rule = "a planned handoff's check takes no such word";
            return Err(Reader::refused(short, &word, rule));
        }
    }
    let peered = reader.set("PEER_OPEN")?.is_some() || reader.set("PEER_LEDGER")?.is_some();
    let event = Reader::name(EVENT);
    read(&|name| match name == event {
        true => peered.then(|| "successor".into()),
        false => var(name),
    })
}

pub(in super::super) fn check_command(var: Var<'_>) -> i32 {
    let by = (0, (own_euid(), &Host::system()));
    match worded(var, |var| commands::stated_as(var, by)) {
        Ok(exercise) => check(&exercise, 0, &remote, &mut Printed),
        Err(why) => usage(&why),
    }
}
