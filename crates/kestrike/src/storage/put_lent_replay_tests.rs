//! Replays the committed `lent_` traces of the PUT owner model `quint/put.qnt` against
//! [`WritableFill`](super::WritableFill).

use std::collections::BTreeSet;

use serde_json::Value;

use super::device::sim::{Captured, Fault, SimControl};
use super::device::{Classification, CommandToken, DeviceStatus, IO_UNIT, PoolKind};
use super::lookup_tests::lookup;
use super::owner_fixture::write_tokens;
use super::publish_tests::{RETRIES, TRIES, budget, key};
use super::record::Crc32c;
use super::volume_fixture::{BUFFER, Device, ample_io, arena_with, step};
use super::writable_tests::{bytes, reserve, wide};
use super::{FillFailure, LookupError, ReceiveError};
use crate::replay_trace::{self, Trace, fixtures};

const MODEL: &[u8] = include_bytes!("../../../../quint/put.qnt");
const STATE: &str = "putCase::put::st";
const LEN: usize = BUFFER as usize + 6000;
const CHUNK: usize = 8192;
const SPANS: [u32; 3] = [4096, 12288, 8192];

const FIXTURES: [(&str, &str); 6] = fixtures!["../net/put_replay_fixtures";
    "lent_checked_ahead",
    "lent_published",
    "lent_refuted_draining",
    "lent_refuted_behind_written",
    "lent_refuted_ended",
    "lent_failed_payload",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    FalseCheckCounted,
    FaultDropped,
}

fn ranges(model: &Value) -> Result<[&str; 3], String> {
    let rows = model["ws"]["#map"].as_array();
    let rows = rows.ok_or_else(|| format!("ws {}", model["ws"]))?;
    let mut states = [None; 3];
    for row in rows {
        let range = row[0].as_u64().filter(|range| *range < 3);
        let range = range.ok_or_else(|| format!("ws key {}", row[0]))? as usize;
        let state = row[1]
            .as_str()
            .ok_or_else(|| format!("ws state {}", row[1]))?;
        if states[range].replace(state).is_some() {
            return Err(format!("ws key {range} repeated"));
        }
    }
    match states {
        [Some(page), Some(low), Some(high)] => Ok([page, low, high]),
        _ => Err(format!("ws {}", model["ws"])),
    }
}

fn span(control: &SimControl, token: CommandToken) -> Option<(u64, u32)> {
    let events = control.capture().events;
    events.iter().find_map(|event| match *event {
        Captured::Submitted {
            token: found,
            device,
            ..
        } if found == token => Some((device.start(), device.byte_len())),
        _ => None,
    })
}

fn ended(control: &SimControl, token: CommandToken) -> Option<bool> {
    let (_, len) = span(control, token)?;
    let events = control.capture().events;
    events.iter().find_map(|event| match *event {
        Captured::Delivered {
            token: found,
            status,
        } if found == token => Some(status.classify(len) == Classification::Success),
        _ => None,
    })
}

fn turns(dev: &mut Device<'_, '_>) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..8 {
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
}

fn pieces_of(fragment: u64) -> Result<std::ops::Range<usize>, String> {
    match fragment {
        0 => Ok(0..1),
        1 => Ok(1..3),
        _ => Err("no fragment of that number".into()),
    }
}

fn replay(json: &str, driver: Driver) -> Result<Vec<(String, bool)>, String> {
    let Trace { states, .. } = replay_trace::opened::<u64>(json, MODEL, "put")?;
    let storage = wide(2, 8);
    let buffers = arena_with(8, 4);
    let mut dev = Device::new(&storage, &buffers);
    dev.control.set_apart(true);
    dev.volume.lend_ahead(true);
    let crc = Crc32c::detect();
    let payload = bytes(LEN, 0x1e47);
    let k = key(1);
    let mut reader = storage.register().map_err(|error| format!("{error:?}"))?;
    let idle = dev.control.outstanding();
    let mut seen = write_tokens(&dev.control).len();
    let (mut fill, mut lease, mut slot) = (None, None, None);
    let mut lent = Vec::new();
    let mut pieces = Vec::new();
    let (mut taken, mut counted) = (0, 0);
    let mut writes: [Option<(CommandToken, u64)>; 3] = [None; 3];
    let mut ordered = 0;
    let mut published = 0;
    let mut reached = Vec::new();
    for (i, state) in states.iter().enumerate().skip(1) {
        let model = &state[STATE];
        let ev = &model["ev"];
        let act = ev["act"].as_str().ok_or("event action")?;
        let ok = ev["ok"].as_bool().ok_or("event flag")?;
        let arg = ev["arg"].as_u64().ok_or("event argument")?;
        let said = |what: String| format!("{act} at {i}: {what}");
        let publishes = published == 0 && model["published"] == 1;
        match act {
            "begin" => {
                let reserved = reserve(&storage, &k, 0, LEN);
                let reserved = reserved.map_err(|error| said(format!("{error:?}")))?;
                slot = Some(reserved.id().slot_index());
                fill = Some(reserved);
            }
            "prepare" => {
                let first = fill.as_ref().and_then(|fill| fill.lends(&dev.volume));
                let first = first.ok_or_else(|| said("the fill lends no piece".into()))?;
                pieces = vec![0..first, first..first + CHUNK, first + CHUNK..LEN];
            }
            "lend" | "data" => {
                let own = pieces_of(arg).map_err(said)?;
                let live = fill.as_mut().ok_or_else(|| said("no fill".into()))?;
                if own.start != taken || pieces.len() != 3 {
                    return Err(said("the fill takes its pieces in order".into()));
                }
                if act == "data" {
                    let body = &payload[pieces[own.start].start..pieces[own.end - 1].end];
                    let took = live.receive(&mut dev.volume, body, &mut ample_io());
                    if took != Ok(body.len()) {
                        return Err(said(format!("{took:?}")));
                    }
                    counted = own.end;
                }
                for range in &pieces[own.clone()] {
                    if act == "data" {
                        break;
                    }
                    let body = &payload[range.clone()];
                    let buffer = buffers.acquire(PoolKind::ReadResponse);
                    let mut buffer = buffer.map_err(|error| said(format!("{error:?}")))?;
                    buffer.bytes_mut()[IO_UNIT..IO_UNIT + body.len()].copy_from_slice(body);
                    let source = buffer.source(IO_UNIT..IO_UNIT + body.len());
                    let piece = source.and_then(|source| source.hold().ok());
                    let piece = piece.ok_or_else(|| said("no hold of the piece".into()))?;
                    let took =
                        live.lend(&mut dev.volume, piece, crc.checksum(body), &mut ample_io());
                    took.map_err(|(_, refusal)| said(format!("{refusal:?}")))?;
                    lent.push(buffer);
                }
                taken = own.end;
            }
            "check" => {
                let own = pieces_of(arg).map_err(said)?;
                let live = fill.as_mut().ok_or_else(|| said("no fill".into()))?;
                let counts = ok || driver == Driver::FalseCheckCounted;
                if counts {
                    for range in &pieces[own.clone()] {
                        let checksum = crc.checksum(&payload[range.clone()]);
                        if !live.verified(range.start as u64, checksum) {
                            return Err(said("the fill counts no piece at that place".into()));
                        }
                    }
                    counted = own.end;
                } else if own.start == counted {
                    let range = &pieces[own.start];
                    let other = !crc.checksum(&payload[range.clone()]);
                    if live.verified(range.start as u64, other) {
                        return Err(said(
                            "the fill counts a piece under another checksum".into(),
                        ));
                    }
                } else {
                    live.refuted();
                }
                match (counts, live.receive(&mut dev.volume, &[], &mut ample_io())) {
                    (true, Ok(0)) => {}
                    (false, Err(ReceiveError::Refuted)) => {
                        fill.take().into_iter().for_each(|refuted| refuted.abort());
                    }
                    (_, offer) => {
                        return Err(said(format!("the offer behind the check: {offer:?}")));
                    }
                }
            }
            "terminal" => {
                let write = usize::try_from(arg)
                    .ok()
                    .and_then(|range| writes.get(range));
                let (token, _) = (write.copied().flatten())
                    .ok_or_else(|| said("no write command of that range".into()))?;
                if ended(&dev.control, token).is_some() {
                    return Err(said(
                        "the range's write command has already completed".into(),
                    ));
                }
                dev.control.release(token);
                if !ok && driver != Driver::FaultDropped {
                    dev.control
                        .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                }
                turns(&mut dev);
                match fill.take() {
                    Some(failed) if failed.terminal_failed(&dev.volume) => {
                        failed.fail(FillFailure::DeviceError);
                    }
                    Some(ready) if ready.is_ready(&dev.volume) => {
                        if !publishes {
                            return Err(said("the fill is ready".into()));
                        }
                        let stored = ready.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
                        lease = Some(stored.map_err(|error| said(format!("{error:?}")))?);
                    }
                    kept => fill = kept,
                }
            }
            "cancel" => {
                let live = fill.take().ok_or_else(|| said("no fill".into()))?;
                live.abort();
            }
            _ => return Err(said("no step of the fill".into())),
        }
        let new = write_tokens(&dev.control).split_off(seen);
        seen += new.len();
        let order = model["order"].as_array();
        let order = order.ok_or_else(|| said(format!("order {}", model["order"])))?;
        let submitted = order.get(ordered..).unwrap_or_default();
        if new.len() != submitted.len() {
            return Err(said(format!("{} write commands accepted", new.len())));
        }
        for (token, range) in new.iter().zip(submitted) {
            dev.control.hold(*token);
            let range = range.as_u64().filter(|range| *range < 3);
            let range = range.ok_or_else(|| said("order names no range".into()))? as usize;
            let (start, len) = span(&dev.control, *token)
                .ok_or_else(|| said("the capture holds no submission of the command".into()))?;
            if len != SPANS[range] {
                return Err(said(format!("range {range} of {len} bytes")));
            }
            writes[range] = Some((*token, start));
        }
        ordered = order.len();
        let starts = writes.map(|write| write.map(|(_, start)| start));
        let low = starts[1]
            .zip(starts[0])
            .map(|(low, page)| low == page + u64::from(SPANS[0]));
        let high = starts[2]
            .zip(starts[1])
            .map(|(high, low)| high == low + u64::from(SPANS[1]));
        if low == Some(false) || high == Some(false) {
            return Err(said(format!("write commands at {starts:?}")));
        }
        let ws = ranges(model).map_err(|error| format!("{error} at {i}"))?;
        let out = ws.iter().filter(|state| **state == "submitted").count();
        if dev.control.outstanding() != idle + out {
            let held = dev.control.outstanding();
            return Err(format!("outstanding at {i}: {held} over {idle} idle"));
        }
        for (range, recorded) in ws.iter().enumerate() {
            let found = match writes[range].map(|(token, _)| ended(&dev.control, token)) {
                None => "none",
                Some(None) => "submitted",
                Some(Some(true)) => "written",
                Some(Some(false)) => "failed",
            };
            if found != *recorded {
                return Err(format!(
                    "range {range} at {i}: {found}, recorded {recorded}"
                ));
            }
        }
        let stage = model["stage"].as_str().ok_or("stage")?;
        if fill.is_some() != matches!(stage, "authority" | "ready") {
            return Err(format!(
                "fill at {i}: live {}, stage {stage}",
                fill.is_some()
            ));
        }
        if fill.as_ref().is_some_and(|live| live.is_ready(&dev.volume)) {
            return Err(format!("ready at {i}"));
        }
        published = model["published"].as_u64().ok_or("published")?;
        let visible = match lookup(&mut reader, &k, RETRIES) {
            Ok(_) => true,
            Err(LookupError::Missing) => false,
            Err(error) => return Err(format!("lookup at {i}: {error:?}")),
        };
        if visible != (published == 1) || lease.is_some() != visible {
            return Err(format!("visible at {i}: {visible}"));
        }
        let rights = slot.map(|slot| storage.live_pool().map(|pool| pool.refs(slot)));
        if published == 0 && rights.is_some_and(|held| held != Some(usize::from(out > 0))) {
            return Err(format!("extent rights at {i}: {rights:?}"));
        }
        reached.push((act.to_owned(), ok));
    }
    turns(&mut dev);
    match lease {
        Some(lease) if dev.read(&lease) != payload => return Err("read back".into()),
        None if lookup(&mut reader, &k, RETRIES).err() != Some(LookupError::Missing) => {
            return Err("the key is visible at the trace's end".into());
        }
        _ => {}
    }
    drop((fill, lent));
    Ok(reached)
}

fn fixture(name: &str) -> &'static str {
    let found = FIXTURES.iter().find(|(fixture, _)| *fixture == name);
    found.expect("a committed trace of that name").1
}

#[test]
fn committed_lent_traces_replay_over_the_fill_with_true_and_false_checks_beside_its_writes() {
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        let steps = replay(json, Driver::Faithful);
        reached.extend(steps.unwrap_or_else(|error| panic!("{name}: {error}")));
    }
    for step in [
        ("lend", true),
        ("data", true),
        ("check", true),
        ("check", false),
        ("terminal", true),
        ("terminal", false),
    ] {
        assert!(
            reached.contains(&(step.0.to_owned(), step.1)),
            "no committed trace reaches {step:?}"
        );
    }
}

#[test]
fn negative_control_a_driver_that_counts_a_false_check_or_drops_a_device_error_fails_the_replay() {
    assert_eq!(
        replay(
            fixture("lent_refuted_behind_written"),
            Driver::FalseCheckCounted
        ),
        Err("check at 7: 1 write commands accepted".into())
    );
    assert_eq!(
        replay(fixture("lent_failed_payload"), Driver::FaultDropped),
        Err("range 2 at 6: written, recorded failed".into())
    );
}

#[test]
fn negative_control_an_altered_trace_fails_at_the_altered_state_or_step() {
    let edited = |name: &str, edit: &dyn Fn(&mut Value)| {
        replay(&replay_trace::edited(fixture(name), edit), Driver::Faithful)
    };
    assert_eq!(
        edited("lent_refuted_ended", &|trace| {
            trace["states"][4][STATE]["ev"]["act"] = "differ".into()
        }),
        Err("differ at 4: no step of the fill".into())
    );
    assert_eq!(
        edited("lent_published", &|trace| {
            trace["states"][7][STATE]["ws"]["#map"][0][1] = "none".into()
        }),
        Err("outstanding at 7: 2 over 0 idle".into())
    );
    assert_eq!(
        edited("lent_refuted_draining", &|trace| {
            trace["states"][5][STATE]["stage"] = "ready".into()
        }),
        Err("fill at 5: live false, stage ready".into())
    );
    assert_eq!(
        edited("lent_published", &|trace| {
            trace["states"][9][STATE]["published"] = serde_json::json!({"#bigint": "0"})
        }),
        Err("terminal at 9: the fill is ready".into())
    );
}
