use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::channel::{Call, Desk, Replied, Server};
use super::inputs::{Base, Reader, Workload};
use super::ledger::{Book, Header, Ledger};
use super::ops::{Local, Op, Ops, Request};
use super::owner::{
    CellRig, Cut, FORM, OpenRecord, Opened, OwnerFile, Shape, Tenure, clean_stop, stop,
};
use super::pattern::{DEFAULT_KEYS, Pattern};
use super::rules::{Answer, Case, Event, Opening, admitted, filled, follows};
use super::state;

pub(crate) const USAGE: &str = "\
owner, start, fill, stop, check: one exercise cycle on a bound EBS volume.
The owner runs from the kestrike test build under a fixture authority with harness-saved coverage;
no shipped binary serves here. Run each ignored case as root in the host's PID namespace:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::commands::<case> --nocapture
start runs the case owner as the transient unit <run>-<cycle>-<ordinal> and prints OPEN; fill writes the
pattern and the ledger; stop ends the unit, releases the device and prints RELEASE; check reads every key,
holds each answer to the seven rules and prints RESULT and CLOCK.
Required variables:
  KESTRIKE_CELL_RUN          the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CYCLE        the cycle, a whole number
  KESTRIKE_CELL_DEVICE       the volume's block node, /dev/<name>
  KESTRIKE_CELL_BYTES        the bytes the owner may write: a multiple of 4096, sizes.volume_gib * 2^30,
                             and at least 4096 below the device's size
  KESTRIKE_CELL_STATE        the state directory: mode 0700 under root-only ancestors, outside /run
  KESTRIKE_CELL_LIMIT_S      seconds of CLOCK_MONOTONIC each wait of a command may take, 1 to 604800
  KESTRIKE_CELL_WC_MANIFEST  the write-combining manifest a bind checks
  KESTRIKE_CELL_WORKLOAD     the workload file, for its sizes and weights
  KESTRIKE_CELL_SEED         the pattern's seed
Optional:
  KESTRIKE_CELL_KEYS         the pattern's key count, 1 to 16777216; 2048 where unset
  KESTRIKE_CELL_EVENT        replace, return, successor or cut: the rule of 4 to 7 that check adds
  KESTRIKE_CELL_PEER_OPEN, KESTRIKE_CELL_PEER_LEDGER
                             the peer's open record and ledger, with the event successor and no other
  KESTRIKE_ALLOW_NO_IOMMU=1  on a host with no guest IOMMU. Behind a stop that exits 1 there, reboot the
                             host before the next bind.
start exits 0 for a warm or cold open, 1 for a refused open or a unit that ended with no open record, 2 for
this text or a unit of the cycle still active. fill exits 0 at the pattern's end and 1 where the owner
refuses or the channel ends. stop exits 0 where a clean stop is on record for the last start and 1 otherwise.
check exits 0 where it printed RESULT and 1 where no owner answers an open that is not refused.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Exercise {
    pub(crate) base: Base,
    pub(crate) workload: PathBuf,
    pub(crate) seed: u64,
    pub(crate) keys: u64,
    pub(crate) event: Event,
    pub(crate) peer: Option<(PathBuf, PathBuf)>,
}

impl Exercise {
    pub(crate) fn read(var: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let reader = Reader(var);
        let base = reader.base()?;
        let (workload, seed) = (reader.path("WORKLOAD")?, reader.number("SEED")?);
        let keys = match reader.set("KEYS") {
            Some(_) => reader.number("KEYS")?,
            None => DEFAULT_KEYS,
        };
        let event = Event::parse(reader.set("EVENT").as_deref()).ok_or(Reader::name("EVENT"))?;
        let peer = match (event, reader.set("PEER_OPEN"), reader.set("PEER_LEDGER")) {
            (Event::Successor, Some(_), Some(_)) => {
                Some((reader.path("PEER_OPEN")?, reader.path("PEER_LEDGER")?))
            }
            (Event::Successor, _, _) => return Err(Reader::name("PEER_OPEN")),
            (_, None, None) => None,
            _ => return Err(Reader::name("PEER_OPEN")),
        };
        Ok(Self {
            base,
            workload,
            seed,
            keys,
            event,
            peer,
        })
    }

    pub(crate) fn header(&self) -> Header {
        Header::new(&self.base.run, self.base.cycle, self.seed, self.keys)
    }

    pub(crate) fn loaded(&self) -> Result<(Pattern, Shape), String> {
        let bytes =
            super::measure::regular(&self.workload).map_err(|_| Reader::name("WORKLOAD"))?;
        let workload = Workload::parse(&bytes)
            .map_err(|error| format!("{}: {error}", Reader::name("WORKLOAD")))?;
        let classes = workload.classes().ok_or(Reader::name("WORKLOAD"))?;
        let pattern = Pattern::new(self.seed, self.keys, classes.clone(), workload.weights())
            .map_err(|error| format!("{}: {error}", Reader::name("KEYS")))?;
        let shape = Shape {
            bytes: self.base.bytes,
            keys: self.keys.checked_mul(2).ok_or(Reader::name("KEYS"))?,
            classes,
            concurrency: 1,
        };
        if self.base.bytes != workload.volume_bytes() || shape.layout().is_err() {
            return Err(Reader::name("BYTES"));
        }
        Ok((pattern, shape))
    }
}

pub(crate) fn serial_held(dir: &Path, base: &Base) -> Result<String, String> {
    let text = state::read(dir, super::record::IDENTITY)
        .map_err(|error| format!("the identity record: {:?}", error.kind()))?
        .ok_or("the state directory holds no identity record")?;
    let value: Value = serde_json::from_str(&text).map_err(|_| "the identity record")?;
    let serial = value["serial"].as_str().ok_or("the identity record")?;
    let namespace = (base.device.file_name())
        .and_then(|name| name.to_str())
        .ok_or("the device's name")?;
    if super::record::identity(base, serial, namespace) != text {
        return Err("the state directory is of another run, cycle, size or device".to_owned());
    }
    Ok(serial.to_owned())
}

pub(crate) fn record_name(kind: &str, ordinal: u64) -> String {
    format!("cell-{kind}.{ordinal}")
}

/// `ordinals` returns ordinals from canonical `cell-<kind>.<ordinal>` names in `dir` in directory iteration order,
/// and returns `InvalidData` for a directory, symlink, or special file with a canonical name.
fn ordinals(dir: &Path, kind: &str) -> std::io::Result<Vec<u64>> {
    let prefix = format!("cell-{kind}.");
    let mut ordinals = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let ordinal = (name.to_str())
            .and_then(|name| name.strip_prefix(&prefix))
            .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse::<u64>().ok())
            .filter(|&ordinal| name.to_str() == Some(&record_name(kind, ordinal)));
        let Some(ordinal) = ordinal else {
            continue;
        };
        if !entry.file_type()?.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{} is no regular file", record_name(kind, ordinal)),
            ));
        }
        ordinals.push(ordinal);
    }
    Ok(ordinals)
}

pub(crate) fn last_start(dir: &Path) -> std::io::Result<u64> {
    Ok(ordinals(dir, "start")?.into_iter().max().unwrap_or(0))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Started {
    pub(crate) boot_id: String,
    pub(crate) monotonic_us: u64,
}

pub(crate) fn start_record(
    base: &Base,
    ordinal: u64,
    boot_id: &str,
    (monotonic_us, boottime_us, wall_us): (u64, Option<u64>, Option<u64>),
) -> String {
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "boot_id": boot_id,
        "monotonic_us": monotonic_us,
        "boottime_us": boottime_us,
        "wall_us": wall_us,
    });
    format!("{value}\n")
}

pub(crate) fn open_record(base: &Base, ordinal: u64, record: &OpenRecord) -> String {
    let mut value = record.json();
    value["form"] = FORM.into();
    value["run"] = base.run.clone().into();
    value["cycle"] = base.cycle.into();
    value["ordinal"] = ordinal.into();
    format!("{value}\n")
}

pub(crate) fn end_record(ordinal: u64, status: i32) -> String {
    format!(
        "{}\n",
        json!({"form": FORM, "ordinal": ordinal, "status": status})
    )
}

fn held(
    dir: &Path,
    kind: &str,
    ordinal: u64,
    base: Option<&Base>,
) -> Result<Option<Value>, String> {
    let name = record_name(kind, ordinal);
    let Some(text) =
        state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?
    else {
        return Ok(None);
    };
    let value: Value = (text.strip_suffix('\n'))
        .and_then(|line| serde_json::from_str(line).ok())
        .filter(|value: &Value| format!("{value}\n") == text)
        .ok_or(format!("{name} is no record"))?;
    let own = value["form"].as_u64() == Some(FORM)
        && value["ordinal"].as_u64() == Some(ordinal)
        && base.is_none_or(|base| {
            value["run"].as_str() == Some(&base.run) && value["cycle"].as_u64() == Some(base.cycle)
        });
    own.then_some(Some(value))
        .ok_or(format!("{name} is of another form, run, cycle or ordinal"))
}

pub(crate) fn end_status(dir: &Path, ordinal: u64) -> Result<Option<i64>, String> {
    match held(dir, "end", ordinal, None)? {
        None => Ok(None),
        Some(value) => (value["status"].as_i64())
            .filter(|status| matches!(status, 0 | 1))
            .map(Some)
            .ok_or("the end record's status".to_owned()),
    }
}

pub(crate) fn opening(
    dir: &Path,
    ordinal: u64,
    base: &Base,
) -> Result<Option<(Opening, String)>, String> {
    let Some(value) = held(dir, "open", ordinal, Some(base))? else {
        return Ok(None);
    };
    let line = format!("{value}\n");
    let opening = Opening::parse(&line).ok_or("the open record's fields")?;
    Ok(Some((opening, line)))
}

pub(crate) fn started(dir: &Path, ordinal: u64, base: &Base) -> Result<Started, String> {
    let value = held(dir, "start", ordinal, Some(base))?.ok_or("no start record stands")?;
    Ok(Started {
        boot_id: (value["boot_id"].as_str())
            .ok_or("the start record's boot id")?
            .to_owned(),
        monotonic_us: (value["monotonic_us"].as_u64()).ok_or("the start record's clock")?,
    })
}

pub(crate) fn clean(dir: &Path, ordinal: u64, open: &Opening, base: &Base) -> Result<bool, String> {
    if open.owner_file {
        return Ok(true);
    }
    let mut before =
        ordinals(dir, "open").map_err(|error| format!("the open records: {:?}", error.kind()))?;
    before.retain(|&before| before < ordinal);
    before.sort_unstable_by(|a, b| b.cmp(a));
    for before in before {
        let tenure =
            opening(dir, before, base)?.is_some_and(|(open, _)| open.open != Opened::Refused);
        if tenure {
            return Ok(end_status(dir, before)? == Some(0));
        }
    }
    Ok(false)
}

pub(crate) fn serve<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    (shape, seed): (&Shape, u64),
    (run, cycle): (&str, u64),
    mut tenure: Tenure<'_, 'a, R::Disk>,
    mut requested: impl FnMut() -> bool,
    (mut clock, limit_s): (impl FnMut() -> Option<u64>, u64),
) -> Result<OwnerFile, Cut> {
    let desk = Desk::new(run, cycle, tenure.volume.session());
    let mut server = match Server::bind(dir, desk) {
        Ok(server) => server,
        Err(error) => {
            let _ = stop(rig, tenure);
            return Err(Cut::new(format!("socket {:?}", error.kind())));
        }
    };
    let drained = match Local::new(rig, dir, &mut tenure, seed, &shape.classes) {
        None => false,
        Some(mut ops) => {
            let mut ended = Vec::with_capacity(1);
            let mut turn = |ops: &mut Local<'_, '_, 'a, R>,
                            server: &mut Server,
                            clock: &mut dyn FnMut() -> Option<u64>| {
                ops.step(&mut ended);
                for (_, outcome) in ended.drain(..) {
                    server.ended(outcome, ops.verified.take(), clock());
                }
            };
            while !requested() {
                turn(&mut ops, &mut server, &mut clock);
                server.turn(&mut ops);
            }
            let in_flight = |ops: &Local<'_, '_, 'a, R>| ops.in_flight();
            let drain = |ops: &mut Local<'_, '_, 'a, R>, clock: &mut dyn FnMut() -> Option<u64>| {
                turn(ops, &mut server, clock);
            };
            settled(&mut ops, in_flight, drain, &mut clock, limit_s)
        }
    };
    drop(server);
    if !drained {
        let _ = stop(rig, tenure);
        return Err(Cut::new("an operation stayed in flight"));
    }
    clean_stop(rig, dir, shape, tenure)
}

/// `settled` returns `true` whenever it observes `in_flight(state) == 0`. The deadline is the first `clock` reading
/// plus `limit_s` seconds, in microseconds. While work remains, `settled` returns `false` if either required clock
/// reading is missing, the conversion or addition overflows, or the pre-turn reading reaches or exceeds the deadline.
pub(crate) fn settled<T>(
    state: &mut T,
    in_flight: impl Fn(&T) -> usize,
    mut turn: impl FnMut(&mut T, &mut dyn FnMut() -> Option<u64>),
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_s: u64,
) -> bool {
    let limit = (limit_s.checked_mul(1_000_000))
        .zip(clock())
        .and_then(|(window, now)| now.checked_add(window));
    while in_flight(state) > 0 {
        if !limit.zip(clock()).is_some_and(|(limit, now)| now < limit) {
            return false;
        }
        turn(state, clock);
    }
    true
}

fn asked(pattern: &Pattern, op: Op, key: u64, version: u64) -> Request {
    Request {
        op,
        key,
        version,
        class: pattern.class(key),
    }
}

pub(crate) fn fill(
    call: &mut dyn Call,
    dir: &Path,
    header: &Header,
    pattern: &Pattern,
) -> Result<(), String> {
    let mut book = match Book::open(dir, header)? {
        None => Book::create(dir, header)?,
        Some((ledger, book)) if ledger.lines.is_empty() => book,
        Some(_) => {
            return Err("the ledger holds acts: a cycle's pattern is written once".to_owned());
        }
    };
    for act in pattern.acts() {
        let reply = call.call(asked(pattern, act.op, act.key, act.version))?;
        if reply.replied != Replied::Acked {
            return Err(format!("the owner answered {:?} to {act:?}", reply.replied));
        }
        book.append(act.op, act.key, act.version, reply.session)?;
    }
    Ok(())
}

pub(crate) struct Scene<'c> {
    pub(crate) pattern: &'c Pattern,
    pub(crate) open: &'c Opening,
    pub(crate) clean: bool,
    pub(crate) event: Event,
    pub(crate) peer: Option<(&'c Opening, &'c Ledger)>,
    pub(crate) start_us: Option<u64>,
}

pub(crate) fn check(
    scene: &Scene<'_>,
    (mut ledger, book): (Ledger, &mut Book),
    call: Option<&mut dyn Call>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<Value, String> {
    let (pattern, open) = (scene.pattern, scene.open);
    if !follows(pattern, &ledger) {
        return Err("the ledger's lines are not the pattern's".to_owned());
    }
    let admitted = admitted(open, scene.clean, scene.event);
    let mut answers = Vec::new();
    let (mut first_us, mut last_us) = (None::<u64>, None);
    if open.open != Opened::Refused {
        let call = call.ok_or("no owner answers")?;
        let mut read = |call: &mut dyn Call, key: u64, ledger: &Ledger| -> Result<Answer, String> {
            let answer = match call.call(asked(pattern, Op::Get, key, 0))?.replied {
                Replied::Hit {
                    version,
                    bytes,
                    at_us,
                } => Answer::Hit {
                    version,
                    bytes,
                    at_us,
                },
                Replied::Miss => Answer::Miss,
                Replied::Foreign => return Err("the owner is of another run or cycle".to_owned()),
                _ => Answer::Other,
            };
            if let (Answer::Hit { at_us, .. }, Some(_)) = (&answer, filled(ledger, key)) {
                first_us = Some(first_us.map_or(*at_us, |first| first.min(*at_us)));
                last_us = clock();
            }
            Ok(answer)
        };
        for key in 0..pattern.keys {
            answers.push(read(call, key, &ledger)?);
        }
        let missed: Vec<(u64, u64)> = (0..pattern.keys)
            .filter(|&key| admitted && answers[key as usize] == Answer::Miss)
            .filter_map(|key| Some((key, filled(&ledger, key)?)))
            .collect();
        for &(key, version) in &missed {
            let reply = call.call(asked(pattern, Op::Fill, key, version))?;
            if reply.replied != Replied::Acked {
                return Err(format!(
                    "the owner answered {:?} to a refill",
                    reply.replied
                ));
            }
            let line = book.append(Op::Fill, key, version, reply.session)?;
            ledger.lines.push(line);
        }
        for &(key, _) in &missed {
            answers[key as usize] = read(call, key, &ledger)?;
        }
    }
    let case = Case {
        pattern,
        ledger: &ledger,
        open,
        clean: scene.clean,
        answers: &answers,
        event: scene.event,
        peer: scene.peer,
    };
    let failed = case.verdict();
    let timed = open.open == Opened::Warm || admitted;
    let since = |at: Option<u64>| {
        at.zip(scene.start_us.filter(|_| timed))
            .and_then(|(at, start)| at.checked_sub(start))
    };
    Ok(json!({
        "ok": failed.is_none(),
        "open": open.open.word(),
        "reason_code": failed.map_or(open.reason_code.clone(), |rule| format!("check:{rule}")),
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "first_hit_ms": since(first_us).map(|us| us / 1_000),
        "refill_s": since(last_us.filter(|_| admitted)).map(|us| us as f64 / 1e6),
    }))
}
