//! For a `replace` in the event arm, `covered_as` sends one `Fill` per key whose last ledger row is an
//! `Invalidate` of the tenure ahead, at that row's version, and then one `Get` of the key.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use serde_json::Value;

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{Put, Seam, Var, check_with, last_open, pinned, told};
use super::super::cell::exercise::Exercise;
use super::super::cell::ledger::{Book, LEDGER, Ledger, Line};
use super::super::cell::ops::{Op, Request};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Arm, Event, Opening};
use super::super::cell::said::Deferred;
use super::super::cell::state;
use super::check::{failed_as, held_ahead, stated};
use super::commands::usage;
use super::instant::Instant;

pub(crate) const COVERED: &str = "check:covered-fill";

pub(crate) const REFUSED_AS: &str = "Covered";

type Ended = (i32, String);

pub(crate) fn covered(ledger: &Ledger, open: &Opening) -> Result<Vec<(u64, u64)>, Ended> {
    let mut last = BTreeMap::new();
    for line in &ledger.lines {
        last.insert(line.key, line);
    }
    let covered: Vec<(u64, u64)> = (last.into_values())
        .filter(|line| line.op == Op::Invalidate && Some(line.session) != open.session)
        .map(|line| (line.key, line.version))
        .collect();
    match covered.is_empty() {
        true => Err((
            1,
            "the ledger holds no key whose last row is an invalidation of the tenure ahead"
                .to_owned(),
        )),
        false => Ok(covered),
    }
}

pub(crate) fn admitted(
    pattern: &Pattern,
    covered: &[(u64, u64)],
    open: &Opening,
    call: &mut dyn Call,
) -> Result<Option<String>, String> {
    for &(key, version) in covered {
        let class = pattern.class(key);
        let mut asked = |op: Op, version: u64| {
            let request = Request {
                op,
                key,
                version,
                class,
            };
            let reply = call.call(request)?;
            let stated = call.refused_as().map(str::to_owned);
            match open.session {
                Some(session) if session == reply.session => Ok((reply.replied, stated)),
                _ => Err(format!(
                    "the owner answers under session {}, and the open record names {:?}",
                    reply.session, open.session
                )),
            }
        };
        match asked(Op::Fill, version)? {
            (Replied::Refused, Some(stated)) if stated == REFUSED_AS => {}
            (Replied::Refused, stated) => {
                return Err(format!(
                    "the owner refused the covered fill of key {key} as {stated:?}; the check passes a fill \
                     that the owner refuses as {REFUSED_AS} at its BEGIN alone"
                ));
            }
            (Replied::Acked, _) => {
                return Ok(Some(format!(
                    "key {key}: the owner acknowledged a fill at version {version}, which an invalidation of \
                     the tenure ahead covers"
                )));
            }
            (other, _) => {
                return Err(format!(
                    "the owner answered {other:?} to the covered fill of key {key}"
                ));
            }
        }
        match asked(Op::Get, 0)?.0 {
            Replied::Miss => {}
            Replied::Hit { .. } => {
                return Ok(Some(format!(
                    "key {key}: a read behind the refused fill at version {version} answered a hit"
                )));
            }
            other => {
                return Err(format!(
                    "the owner answered {other:?} to the read of key {key} behind its covered fill"
                ));
            }
        }
    }
    Ok(None)
}

pub(crate) fn covered_over<C: Call>(
    exercise: &Exercise,
    (pattern, ledger, open): (&Pattern, &Ledger, &Opening),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> Result<Option<&'static str>, Ended> {
    let covered = covered(ledger, open)?;
    let mut call = connect(exercise, pattern, open).map_err(|why| (1, why))?;
    let admitted = admitted(pattern, &covered, open, &mut call).map_err(|why| (1, why))?;
    Ok(admitted.map(|why| {
        told(format_args!("{why}"));
        COVERED
    }))
}

pub(crate) fn failed(printed: &mut Vec<u8>, report: &[u8], rule: &str) -> Option<Vec<u8>> {
    let mut result = stated(printed)?;
    failed_as(&mut result, rule);
    let text = std::str::from_utf8(report).ok()?;
    let mut report: Value = serde_json::from_str(text.strip_suffix('\n')?).ok()?;
    report
        .as_object_mut()?
        .insert("result".to_owned(), result.clone());
    let text = String::from_utf8_lossy(printed).into_owned();
    let lines: Vec<String> = (text.split('\n'))
        .map(|line| match line.strip_prefix("RESULT ") {
            Some(_) => format!("RESULT {result}"),
            None => line.to_owned(),
        })
        .collect();
    *printed = lines.join("\n").into_bytes();
    Some(format!("{report}\n").into_bytes())
}

type Handed = (
    Option<File>,
    Option<(String, Vec<u8>)>,
    Option<(Ledger, Book)>,
);

pub(crate) fn covered_as<C: Call>(
    mut exercise: Exercise,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    printed: &mut Vec<u8>,
    handed: Handed,
) -> i32 {
    let ended = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let (held, (name, report), (ledger, book)) = match handed {
        (Some(held), Some(report), Some(kept)) => (held, report, kept),
        (None, None, None) => {
            return usage(
                "the cell's check handed over no report: a check of a replace takes no instant of a hold",
            );
        }
        _ => {
            let why = "the cell's check exited 0 and handed over no state directory, no report or no ledger";
            return ended(why.to_owned());
        }
    };
    let Some(result) = stated(printed) else {
        return ended("the cell's check printed no one RESULT line".to_owned());
    };
    exercise.base.state = pinned(&held);
    let judged = match result["ok"] == true {
        true => (exercise.snapshot().map_err(|why| (2, why))).and_then(|workload| {
            let (pattern, _) = exercise.shaped(&workload, None).map_err(|why| (2, why))?;
            let (_, open) = last_open(&exercise, &workload).map_err(|why| (2, why))?;
            covered_over(&exercise, (&pattern, &ledger, &open), connect)
        }),
        false => Ok(None),
    };
    let report = match judged {
        Ok(None) => Some(report),
        Ok(Some(rule)) => failed(printed, &report, rule),
        Err((exit, why)) => {
            return match exit {
                2 => usage(&why),
                _ => ended(why),
            };
        }
    };
    if let Err(why) = super::crash::ledger_named(&exercise.base.state) {
        return ended(why);
    }
    let published = match report {
        Some(report) => state::publish(&exercise.base.state, &name, &report),
        None => Err(std::io::ErrorKind::InvalidData.into()),
    };
    drop(book);
    match published {
        Ok(()) => 0,
        Err(error) => ended(format!("the check report: {:?}", error.kind())),
    }
}

const RECHECKED: &str = "the ledger holds a row under the judged open's session: a check of this start has \
                         run, and a cycle whose check ended with 1 or 2 is ended";

fn rechecked(exercise: &Exercise, open: &Opening) -> Result<bool, String> {
    let unread = |error: std::io::Error| format!("the ledger: {:?}", error.kind());
    let text = std::fs::read_to_string(exercise.base.state.join(LEDGER)).map_err(unread)?;
    let ledger = Ledger::parse(&text, Some(&exercise.header()))?;
    let judged = |line: &Line| Some(line.session) == open.session;
    Ok(ledger.lines.iter().any(judged))
}

/// `checked` is the cell's check as the gated check's command runs it. For every cycle but a `replace` in the
/// event arm it runs the cell's check with that check's own report, and hands it the proof of a cycle that
/// was cut inside its first start ([`held_ahead`]) under `instant`, the instant the gated check admitted:
/// the cell's check asks the proof only where it would refuse a warm or cold open for its missing pattern
/// record. For a `replace` in the event arm it holds the cell's report back, runs the step of
/// [`covered_as`] behind a status of 0 and publishes the report once; that check takes no proof.
pub(crate) fn checked<C: Call, D: Call>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    (listening, connect_cell): (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<D, String>,
    instant: Option<Instant>,
    clock: &mut dyn FnMut() -> Option<u64>,
    printed: &mut Vec<u8>,
) -> i32 {
    let _said = Deferred::begin();
    let exercise = match Exercise::read(var) {
        Ok(exercise) if (exercise.event, exercise.arm) == (Event::Replace, Arm::Event) => exercise,
        _ => {
            let unsent = |exercise: &Exercise, last: u64, open: &Opening| {
                instant.is_some_and(|instant| held_ahead(instant, exercise, last, open))
            };
            let seams = (listening, connect_cell);
            let proving = (Seam::proving(&unsent), None);
            return check_with(var, caller, seams, clock, printed, proving);
        }
    };
    let (mut report, mut kept, mut held) = (None, None, None);
    let mut hold = |_: &Path, name: &str, bytes: &[u8], _: Put| {
        report = Some((name.to_owned(), bytes.to_vec()));
        Ok(())
    };
    let again = std::cell::Cell::new(false);
    let once = |exercise: &Exercise, pattern: &Pattern, open: &Opening| {
        again.set(rechecked(exercise, open)?);
        match again.get() {
            true => Err(RECHECKED.to_owned()),
            false => connect_cell(exercise, pattern, open),
        }
    };
    let seams = (listening, once);
    let handed = (Seam::keeping(&mut hold, &mut kept), Some(&mut held));
    match check_with(var, caller, seams, clock, printed, handed) {
        _ if again.get() => 2,
        0 => covered_as(exercise, connect, printed, (held, report, kept)),
        exit => exit,
    }
}
