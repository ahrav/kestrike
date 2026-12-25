//! For a `replace` in the event arm, `covered_as` sends one `Fill` per key whose last ledger row is an
//! `Invalidate` of the tenure ahead, at that row's version, and then one `Get` of the key.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{
    Put, Var, check_as, check_with, last_open, pinned, state_held, stated_as, told,
};
use super::super::cell::exercise::Exercise;
use super::super::cell::ledger::{Book, Ledger};
use super::super::cell::ops::{Op, Request};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::{Arm, Event, Opening};
use super::super::cell::state;
use super::check::{failed_as, stated};
use super::commands::usage;

pub(crate) const COVERED: &str = "check:covered-fill";

pub(crate) const CONTENDED: &str = "Contended";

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
    (pattern, ledger, open): (&Pattern, &Ledger, &Opening),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
) -> Result<Option<&'static str>, Ended> {
    let covered = covered(pattern, ledger, open)?;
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

type Report = Option<(String, Vec<u8>)>;

pub(crate) fn covered_as<C: Call>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    (printed, report): (&mut Vec<u8>, Report),
) -> i32 {
    let ended = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let mut exercise = match stated_as(var, (owner, caller)) {
        Ok(exercise) => exercise,
        Err(why) => return usage(&why),
    };
    let Some((name, report)) = report else {
        return usage(
            "the cell's check handed over no report: a check of a replace takes no instant of a hold",
        );
    };
    let Some(result) = stated(printed) else {
        return ended("the cell's check printed no one RESULT line".to_owned());
    };
    let held = match state_held(&exercise.base.state, owner) {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    exercise.base.state = pinned(&held);
    let dir = exercise.base.state.clone();
    let (ledger, book) = match Book::open(&dir, &exercise.header()) {
        Ok(Some(read)) => read,
        Ok(None) => return ended("no ledger stands behind the cell's check".to_owned()),
        Err(why) => return usage(&why),
    };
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
        Err((2, why)) => return usage(&why),
        Err((_, why)) => return ended(why),
    };
    let published = match report {
        Some(report) => state::publish(&dir, &name, &report),
        None => Err(std::io::ErrorKind::InvalidData.into()),
    };
    drop(book);
    match published {
        Ok(()) => 0,
        Err(error) => ended(format!("the check report: {:?}", error.kind())),
    }
}

pub(crate) fn checked<C: Call, D: Call>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    seams: (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    connect: impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<D, String>,
    clock: &mut dyn FnMut() -> Option<u64>,
    printed: &mut Vec<u8>,
) -> i32 {
    let replaced = Exercise::read(var)
        .is_ok_and(|exercise| (exercise.event, exercise.arm) == (Event::Replace, Arm::Event));
    if !replaced {
        return check_as(var, caller, seams, clock, printed);
    }
    let mut report = None;
    let mut hold = |_: &Path, name: &str, bytes: &[u8], _: Put| {
        report = Some((name.to_owned(), bytes.to_vec()));
        Ok(())
    };
    match check_with(var, caller, seams, clock, printed, Some(&mut hold)) {
        0 => covered_as(var, caller, connect, (printed, report)),
        exit => exit,
    }
}
