use std::io::{Read, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::cell::binding::Host as CellHost;
use super::super::cell::commands::{Var, pinned, ruled, told};
use super::super::cell::exercise::{
    ending, identity_serial, last_start, opening, ordinals, record_name,
};
use super::super::cell::inputs::{Base, Reader, placed};
use super::super::cell::measure::tagged;
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::returned::change_of;
use super::super::cell::state;
use super::super::cell::tools::{hex, sha256_of};
use super::super::cell::units::Units;
use super::authority::{held_by, reason, relaid, standing_key, stated_by, zoned};
use super::commands::usage;
use super::instants::{line, recorded};
use super::replace::{ROOT_BYTES, Root, at_rest, blank, node_within};
use super::returned::unhex;
use super::zone::{Disks, with_lock};
use crate::failover::records::Reach;

pub(crate) const ROOT: &str = "root";
pub(crate) const RESTORED: &str = "restored";
const _: () = assert!(ROOT_BYTES == crate::storage::recovery::ROOT_AREA);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    serial: String,
    sha256: String,
    area: String,
}

fn standing(dir: &Path, base: &Base) -> Result<Option<(Kept, Vec<u8>)>, String> {
    let made =
        ordinals(dir, ROOT).map_err(|error| format!("the root records: {:?}", error.kind()))?;
    let ordinal = match made[..] {
        [] => return Ok(None),
        [ordinal] => ordinal,
        _ => return Err("more than one root record stands in the state directory".to_owned()),
    };
    let name = record_name(ROOT, ordinal);
    let kept: Option<Kept> = recorded(dir, ROOT, ordinal, base)?;
    let kept = kept.ok_or_else(|| format!("{name} stood in the listing and stands no longer"))?;
    let area = unhex(&kept.area)
        .filter(|area| area.len() == ROOT_BYTES && sha256_of(area) == kept.sha256)
        .ok_or_else(|| format!("{name} holds no whole root area"))?;
    Ok(Some((kept, area)))
}

pub(crate) fn kept(dir: &Path, base: &Base) -> Result<Value, String> {
    let zeroed = |(kept, _): (Kept, Vec<u8>)| json!({"serial": kept.serial, "bytes": ROOT_BYTES, "sha256": kept.sha256, "zeroed": true});
    Ok(standing(dir, base)?.map_or(Value::Null, zeroed))
}

pub(crate) fn overwritten(node: &Path, area: Vec<u8>, limit_s: u64) -> Result<(), String> {
    let node = node.to_owned();
    let same = node_within(limit_s, move || {
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_EXCL)
            .open(&node)?;
        file.write_all(&area)?;
        file.sync_all()?;
        file.rewind()?;
        let mut back = vec![0; area.len()];
        file.read_exact(&mut back)?;
        Ok(back == area)
    });
    match same.map_err(|why| format!("the root area's write: {why}"))? {
        true => Ok(()),
        false => Err("the root area does not read back as written".to_owned()),
    }
}

type Writing<'n> = &'n dyn Fn(&Path, Vec<u8>, u64) -> Result<(), String>;

pub(crate) struct Node<'n> {
    pub(crate) identity: Option<(String, String)>,
    pub(crate) read: Root<'n>,
    pub(crate) write: Writing<'n>,
}

struct Rest<'r> {
    dir: &'r Path,
    base: &'r Base,
    last: u64,
}

fn rested<'r>(
    lock: &crate::bind::OwnerLock,
    (dir, base): (&'r Path, &'r Base),
    node: &Node<'_>,
) -> Result<Rest<'r>, String> {
    let (_, boot) = (node.identity.as_ref())
        .ok_or_else(|| "the host's instance and boot ids are unreadable".to_owned())?;
    at_rest(lock, boot)?;
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    let open = opening(dir, last, base)?.map(|(open, _)| open.open);
    if open.is_none_or(|open| open == Opened::Refused)
        || ending(dir, last, base)? != Some((0, true))
    {
        return Err(format!(
            "start {last} states no accepted open and clean stop"
        ));
    }
    Ok(Rest { dir, base, last })
}

fn presented(base: &Base, disks: &Disks<'_>, volume: &str) -> Result<(), String> {
    let found = (disks.located)(volume, &disks.serial)?;
    let node = base.device.file_name().and_then(|node| node.to_str());
    match node == Some(found.namespace()) {
        true => Ok(()),
        false => Err(format!(
            "{}: another block node than that of {}",
            Reader::name("DEVICE"),
            disks.serial
        )),
    }
}

fn blanked(
    rest: &Rest<'_>,
    volume: &str,
    disks: &Disks<'_>,
    node: &Node<'_>,
) -> Result<Value, (i32, String)> {
    let refused = |why: String| (2, why);
    let failed = |why: String| (1, why);
    let (dir, base) = (rest.dir, rest.base);
    if disks.reach != Reach::Attached {
        let why =
            "a blank disk of kind nvme is another disk in the slot, and no root area is zeroed";
        return Err(refused(why.to_owned()));
    }
    if identity_serial(dir, base).map_err(refused)? != disks.serial {
        let why = "the identity record names another disk than the stated one";
        return Err(refused(why.to_owned()));
    }
    if standing(dir, base).map_err(refused)?.is_some() {
        return Err(refused(
            "a root record stands: a cycle zeroes one area".to_owned(),
        ));
    }
    super::super::cell::replace::unchanged(dir).map_err(refused)?;
    presented(base, disks, volume).map_err(refused)?;
    let area = (node.read)(&base.device, base.limit_s).map_err(refused)?;
    if area.len() != ROOT_BYTES || area.iter().all(|byte| *byte == 0) {
        return Err(refused("the disk holds no root to keep".to_owned()));
    }
    let kept = Kept {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: rest.last,
        serial: disks.serial.clone(),
        sha256: sha256_of(&area),
        area: hex(&area),
    };
    let name = record_name(ROOT, rest.last);
    state::lodged_first(dir, &name, line(&kept).as_bytes())
        .map_err(|error| failed(format!("{name}: {:?}", error.kind())))?;
    (node.write)(&base.device, vec![0; ROOT_BYTES], base.limit_s)
        .map_err(|why| failed(format!("{why}; {name} holds the bytes")))?;
    self::kept(dir, base).map_err(failed)
}

fn brought_back(
    lock: &mut crate::bind::OwnerLock,
    rest: &Rest<'_>,
    laid: (
        &crate::failover::record::LocalRecord,
        &super::authority::Assigned,
    ),
    disks: &Disks<'_>,
    node: &Node<'_>,
) -> Result<Value, (i32, String)> {
    let refused = |why: String| (2, why);
    let failed = |why: String| (1, why);
    let (dir, base) = (rest.dir, rest.base);
    let change = change_of(dir, base).map_err(refused)?;
    if change.is_none_or(|changed| changed.change.former.serial != disks.serial) {
        let why = "no generation record of the cycle names the stated disk its former";
        return Err(refused(why.to_owned()));
    }
    let volume = laid.0.binding().volume.as_str();
    presented(base, disks, volume).map_err(refused)?;
    let kept = standing(dir, base).map_err(refused)?;
    if kept.is_none() && disks.reach == Reach::Attached {
        return Err(refused("no root record of the volume stands".to_owned()));
    }
    let key = standing_key(lock).map_err(|unlaid| refused(reason(&unlaid)))?;
    let sha256 = match kept {
        Some((kept, _)) if kept.serial != disks.serial => {
            return Err(refused("the root record is of another disk".to_owned()));
        }
        Some((kept, area)) => {
            blank((node.read)(&base.device, base.limit_s)).map_err(refused)?;
            (node.write)(&base.device, area, base.limit_s).map_err(failed)?;
            Some(kept.sha256)
        }
        None => None,
    };
    relaid(lock, laid.0, (laid.1, &key)).map_err(|unlaid| failed(reason(&unlaid)))?;
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": rest.last,
        "serial": disks.serial,
        "volume": volume,
        "root": sha256.map(|sha256| json!({"bytes": ROOT_BYTES, "sha256": sha256})),
    });
    let name = record_name(RESTORED, rest.last);
    state::publish(dir, &name, format!("{value}\n").as_bytes())
        .map_err(|error| failed(format!("{name}: {:?}", error.kind())))?;
    Ok(value)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Blank,
    Return,
}

pub(crate) fn stepped_by<U: Units>(
    step: Step,
    var: Var<'_>,
    (owner, caller): (u32, (u32, &CellHost)),
    units: impl FnOnce(&Base) -> U,
    (disks, node): (&Disks<'_>, &Node<'_>),
    out: &mut impl Write,
) -> i32 {
    let failed = |why: String| {
        told(format_args!("{why}"));
        1
    };
    let read = Reader(var).base().and_then(|base| {
        ruled(&base, owner, caller)?;
        let (_, local) = stated_by(var, &placed)?;
        let signed = zoned(var, disks.reach)?;
        let held = held_by(&base.state, owner, &placed)?;
        Ok((base, local, signed, held))
    });
    let (base, local, signed, held) = match read {
        Ok(read) => read,
        Err(why) => return usage(&why),
    };
    let base = Base {
        state: pinned(&held),
        ..base
    };
    let (command, tag) = match step {
        Step::Blank => ("blank", "ROOT"),
        Step::Return => ("return", "RESTORED"),
    };
    with_lock(&base, command, units, |lock| {
        let anchored = lock.0.directory().anchored();
        let rest = match rested(&lock.0, (&anchored, &base), node) {
            Ok(rest) => rest,
            Err(why) => return usage(&why),
        };
        let stepped = match step {
            Step::Blank => blanked(&rest, &local.binding().volume, disks, node),
            Step::Return => brought_back(&mut lock.0, &rest, (&local, &signed), disks, node),
        };
        match stepped {
            Ok(value) => match tagged(out, tag, &value.to_string()) {
                Ok(()) => 0,
                Err(error) => failed(format!("standard output: {:?}", error.kind())),
            },
            Err((2, why)) => usage(&why),
            Err((_, why)) => failed(why),
        }
    })
}
