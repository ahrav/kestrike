//! For a `replace` in the event arm, `covered_as` sends one `Fill` per key whose last ledger row is an
//! `Invalidate` of the tenure ahead, at that row's version, and then one `Get` of the key.

use std::collections::BTreeMap;

use serde_json::Value;

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{Var, last_open, pinned, state_held, stated_as, told};
use super::super::cell::exercise::Exercise;
use super::super::cell::ledger::{Book, Ledger};
use super::super::cell::ops::{Op, Request};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Arm, Event, Opening};
use super::check::{failed_as, stated};
use super::commands::usage;
use super::replace::explains;

pub(crate) const COVERED: &str = "check:covered-fill";

pub(crate) const CONTENDED: &str = "Contended";

const UNEXPLAINED: &str = "check:4";

type Ended = (i32, String);

pub(crate) fn covered(
    pattern: &Pattern,
    ledger: &Ledger,
    open: &Opening,
) -> Result<Vec<(u64, u64)>, Ended> {
    let ahead = |session: u64| Some(session) != open.session;
    let rows = (ledger.lines.iter())
        .filter(|line| ahead(line.session))
        .map(|line| (line.op, line.key, line.version));
    if !rows.eq(pattern.steps().map(|act| (act.op, act.key, act.version))) {
        let why = "the ledger's rows ahead of the judged open are not the pattern's acts in whole and in order";
        return Err((1, why.to_owned()));
    }
    let mut last = BTreeMap::new();
    for line in &ledger.lines {
        last.insert(line.key, line);
    }
    let covered: Vec<(u64, u64)> = (last.into_values())
        .filter(|line| line.op == Op::Invalidate && ahead(line.session))
        .map(|line| (line.key, line.version))
        .collect();
    match covered.is_empty() {
        true => Err((
            2,
            "the pattern of this seed and key count leaves no key invalidated, so the check sends no covered fill"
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
            (Replied::Refused, Some(stated)) if stated == CONTENDED => {}
            (Replied::Refused, stated) => {
                return Err(format!(
                    "the owner refused the covered fill of key {key} as {stated:?}; the check passes a fill \
                     that the owner refuses as {CONTENDED} alone"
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
    (last, open): (u64, &Opening),
    pattern: &Pattern,
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> Result<Option<&'static str>, Ended> {
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    if !explains(dir, base, last, open).map_err(|why| (2, why))? {
        return Ok(Some(UNEXPLAINED));
    }
    let held = Book::open(dir, &exercise.header()).map_err(|why| (2, why))?;
    let (ledger, book) = held.ok_or((1, "no ledger stands behind the cell's check".to_owned()))?;
    let covered = covered(pattern, &ledger, open)?;
    let mut call = connect(exercise, pattern, open).map_err(|why| (1, why))?;
    let admitted = admitted(pattern, &covered, open, &mut call).map_err(|why| (1, why))?;
    drop(book);
    Ok(admitted.map(|why| {
        told(format_args!("{why}"));
        COVERED
    }))
}

pub(crate) fn failed(printed: &mut Vec<u8>, mut result: Value, rule: &str) {
    failed_as(&mut result, rule);
    let text = String::from_utf8_lossy(printed).into_owned();
    let lines: Vec<String> = (text.split('\n'))
        .map(|line| match line.strip_prefix("RESULT ") {
            Some(_) => format!("RESULT {result}"),
            None => line.to_owned(),
        })
        .collect();
    *printed = lines.join("\n").into_bytes();
}

pub(crate) fn covered_as<C: Call>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    printed: &mut Vec<u8>,
) -> i32 {
    let mut exercise = match stated_as(var, (owner, caller)) {
        Ok(exercise) => exercise,
        Err(why) => return usage(&why),
    };
    let result = match stated(printed) {
        Some(result) if result["ok"] == true => result,
        _ => return 0,
    };
    if (exercise.event, exercise.arm) != (Event::Replace, Arm::Event) {
        return 0;
    }
    let judged = state_held(&exercise.base.state, owner)
        .map_err(|why| (2, why))
        .and_then(|held| {
            exercise.base.state = pinned(&held);
            let workload = exercise.snapshot().map_err(|why| (2, why))?;
            let (pattern, _) = exercise.shaped(&workload, None).map_err(|why| (2, why))?;
            let (last, open) = last_open(&exercise, &workload).map_err(|why| (2, why))?;
            covered_over(&exercise, (last, &open), &pattern, connect)
        });
    match judged {
        Ok(None) => 0,
        Ok(Some(rule)) => {
            failed(printed, result, rule);
            0
        }
        Err((2, why)) => usage(&why),
        Err((_, why)) => {
            told(format_args!("{why}"));
            1
        }
    }
}
