use std::fs::File;
use std::io;
use std::io::Write;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::cell::binding::Host as CellHost;
use super::super::cell::commands::{Var, pinned, ruled, told};
use super::super::cell::exercise::{accepted_opens, held, identity_serial, ordinals, record_name};
use super::super::cell::inputs::{Base, Reader, placed};
use super::super::cell::measure::{node_serial, shown_attribute, shown_identity, tagged};
use super::super::cell::owner::FORM;
use super::super::cell::replace::{unchanged, unstaged};
use super::super::cell::returned::change_of;
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::super::cell::tools::{hex, sha256_of};
use super::super::cell::units::Units;
use super::authority::{held_by, relaid, rewritten, standing_key, stated_by, zoned};
use super::commands::usage;
use super::instants::{line, recorded};
use super::replace::{ROOT_BYTES, at_rest, blank, bound, gated_stop, node_within};
use super::returned::unhex;
use super::zone::{Disks, LOOP, with_lock};
use crate::bind::{ASSIGNMENT_NAME, AUTHORITY_NAME};
use crate::failover::record::LocalRecord;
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

fn standing(dir: &Path, base: &Base) -> Result<Option<(Kept, [u8; ROOT_BYTES])>, String> {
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
        .and_then(|area| <[u8; ROOT_BYTES]>::try_from(area).ok())
        .filter(|area| sha256_of(area) == kept.sha256)
        .ok_or_else(|| format!("{name} holds no whole root area"))?;
    Ok(Some((kept, area)))
}

pub(crate) fn kept(dir: &Path, base: &Base) -> Result<Option<(String, Value)>, String> {
    let shown = |(kept, _): (Kept, [u8; ROOT_BYTES])| {
        let row = json!({"serial": kept.serial, "bytes": ROOT_BYTES, "sha256": kept.sha256});
        (kept.serial, row)
    };
    Ok(standing(dir, base)?.map(shown))
}

pub(crate) struct Raw {
    pub(crate) file: File,
    pub(crate) rdev: u64,
    pub(crate) block: bool,
}

pub(crate) type Open = Arc<dyn Fn(&Path, bool) -> io::Result<Raw> + Send + Sync>;

pub(crate) fn direct(node: &Path, write: bool) -> io::Result<Raw> {
    let alone = if write { libc::O_EXCL } else { 0 };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(write)
        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK | alone)
        .open(node)?;
    let meta = file.metadata()?;
    Ok(Raw {
        rdev: meta.rdev(),
        block: meta.file_type().is_block_device(),
        file,
    })
}

const ALIGNED: usize = 4096;

fn aligned<T>(act: impl FnOnce(&mut [u8]) -> io::Result<T>) -> io::Result<T> {
    let mut bytes = vec![0; ROOT_BYTES + ALIGNED];
    let at = bytes.as_ptr().align_offset(ALIGNED);
    act(&mut bytes[at..at + ROOT_BYTES])
}

fn read_from(file: &File) -> io::Result<Vec<u8>> {
    aligned(|bytes| {
        file.read_exact_at(bytes, 0)?;
        Ok(bytes.to_vec())
    })
}

pub(crate) struct Area(File);

impl Area {
    pub(crate) fn overwritten(&self, area: &[u8; ROOT_BYTES]) -> Result<(), String> {
        let written = aligned(|bytes| {
            bytes.copy_from_slice(area);
            self.0.write_all_at(bytes, 0)
        });
        let back = written
            .and_then(|()| self.0.sync_all())
            .and_then(|()| read_from(&self.0))
            .map_err(|error| format!("the root area's write: {:?}", error.kind()))?;
        match back == area {
            true => Ok(()),
            false => Err("the root area does not read back as written".to_owned()),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Nodes {
    pub(crate) sys: PathBuf,
    pub(crate) open: Open,
}

impl Nodes {
    pub(crate) fn system(host: &CellHost) -> Self {
        Self {
            sys: host.sys().to_path_buf(),
            open: Arc::new(direct),
        }
    }

    fn own(&self, node: &Path, serial: &str, raw: &Raw) -> bool {
        let number = format!("{}:{}", libc::major(raw.rdev), libc::minor(raw.rdev));
        let numbered = node.file_name().and_then(|namespace| {
            let namespace = self.sys.join("block").join(namespace);
            shown_attribute(&self.sys, &namespace.join("dev"))
        });
        let own = shown_identity(&self.sys, &node_serial(&self.sys, raw.rdev));
        raw.block && numbered == Some(number) && own.as_deref() == Some(serial)
    }

    pub(crate) fn area(
        &self,
        (node, serial): (&Path, &str),
        write: bool,
        limit_s: u64,
    ) -> Result<(Area, Vec<u8>), String> {
        let (nodes, node, serial) = (self.clone(), node.to_owned(), serial.to_owned());
        node_within(limit_s, move || {
            let raw = (nodes.open)(&node, write)?;
            if !nodes.own(&node, &serial, &raw) {
                let node = node.display();
                return Ok(Err(format!(
                    "{node} is no block device of its namespace's numbers and the serial {serial}"
                )));
            }
            let bytes = read_from(&raw.file)?;
            Ok(Ok((Area(raw.file), bytes)))
        })?
    }

    pub(crate) fn root(&self, node: &Path, serial: &str, limit_s: u64) -> Result<Vec<u8>, String> {
        self.area((node, serial), false, limit_s)
            .map(|(_, bytes)| bytes)
    }
}

pub(crate) struct Node<'n> {
    pub(crate) identity: Option<(String, String)>,
    pub(crate) nodes: &'n Nodes,
}

struct Rest<'r> {
    dir: &'r Path,
    base: &'r Base,
    last: u64,
    open: Opening,
}

fn rested<'r>(
    lock: &crate::bind::OwnerLock,
    (dir, base): (&'r Path, &'r Base),
    local: &LocalRecord,
    node: &Node<'_>,
) -> Result<Rest<'r>, String> {
    let (instance, boot) = (node.identity.as_ref())
        .ok_or_else(|| "the host's instance and boot ids are unreadable".to_owned())?;
    if bound(local, instance).is_none() {
        let name = Reader::name(super::authority::INSTANCE);
        return Err(format!("{name}: this host is {instance}"));
    }
    at_rest(lock, boot)?;
    let (last, open) = gated_stop(dir, base)?;
    Ok(Rest {
        dir,
        base,
        last,
        open,
    })
}

fn moved_from(dir: &Path, base: &Base, change: u64) -> Result<(String, String), String> {
    let row = change
        .checked_sub(1)
        .ok_or("a change ahead of each start")?;
    let name = record_name(LOOP, row);
    let row = held(dir, LOOP, row, base)?.ok_or_else(|| format!("{name} is missing"))?;
    let former = row["former"]
        .as_str()
        .zip(row["tenure"]["before"]["volume"].as_str());
    former
        .filter(|_| row["ok"] == true && row["moved"] == true)
        .map(|(serial, volume)| (serial.to_owned(), volume.to_owned()))
        .ok_or_else(|| format!("{name} states no passing move of a former disk"))
}

fn returns(rest: &Rest<'_>, (serial, volume): (&str, &str)) -> Result<Option<Kept>, String> {
    let (dir, base) = (rest.dir, rest.base);
    let changed = change_of(dir, base)?.filter(|changed| changed.change.former.serial == serial);
    let changed =
        changed.ok_or("no generation record of the cycle names the stated disk its former")?;
    let successor = &changed.change.successor;
    let own = rest.last >= changed.ordinal && rest.open.generation == Some(successor.generation);
    if !own || identity_serial(dir, base)? != successor.serial {
        return Err(format!(
            "start {} is no clean stop of the successor at generation {}",
            rest.last, successor.generation
        ));
    }
    if moved_from(dir, base, changed.ordinal)? != (serial.to_owned(), volume.to_owned()) {
        return Err(format!(
            "the loop moved the shard from another disk than {serial} as {volume}"
        ));
    }
    let opens = accepted_opens(dir, base, changed.ordinal.saturating_sub(1))?;
    let kept = standing(dir, base)?.map(|(kept, _)| kept);
    let own = |kept: &Kept| {
        kept.serial == serial
            && opens
                .last()
                .is_some_and(|(ordinal, _)| *ordinal == kept.ordinal)
    };
    match kept {
        Some(kept) if !own(&kept) => {
            let name = record_name(ROOT, kept.ordinal);
            Err(format!(
                "{name} is not of the former disk's last accepted start"
            ))
        }
        kept => Ok(kept),
    }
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
    let name = record_name(ROOT, rest.last);
    unchanged(dir)
        .and_then(|()| unstaged(dir, &[&name]))
        .map_err(refused)?;
    presented(base, disks, volume).map_err(refused)?;
    let disk = (base.device.as_path(), disks.serial.as_str());
    let (area, bytes) = (node.nodes.area(disk, true, base.limit_s)).map_err(refused)?;
    let whole = <&[u8; ROOT_BYTES]>::try_from(&bytes[..]).ok();
    let whole = whole.filter(|bytes| bytes.iter().any(|byte| *byte != 0));
    let whole = whole.ok_or_else(|| refused("the disk holds no root to keep".to_owned()))?;
    let kept = Kept {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: rest.last,
        serial: disks.serial.clone(),
        sha256: sha256_of(whole),
        area: hex(whole),
    };
    state::lodged_first(dir, &name, line(&kept).as_bytes())
        .map_err(|error| failed(format!("{name}: {:?}", error.kind())))?;
    zeroed(&area, whole, &|| backed(dir, base, (&kept, whole))).map_err(failed)?;
    Ok(json!({
        "serial": kept.serial,
        "bytes": ROOT_BYTES,
        "sha256": kept.sha256,
        "zeroed": true,
    }))
}

fn backed(
    dir: &Path,
    base: &Base,
    (kept, whole): (&Kept, &[u8; ROOT_BYTES]),
) -> Result<(), String> {
    match standing(dir, base)? {
        Some((stood, bytes)) if stood == *kept && bytes == *whole => Ok(()),
        _ => Err(format!(
            "{} does not hold the bytes that stood on the disk",
            record_name(ROOT, kept.ordinal)
        )),
    }
}

fn zeroed(
    area: &Area,
    whole: &[u8; ROOT_BYTES],
    backed: &dyn Fn() -> Result<(), String>,
) -> Result<(), String> {
    backed().map_err(|why| format!("{why}; the root area stands as it stood"))?;
    let Err(why) = area.overwritten(&[0; ROOT_BYTES]).and_then(|()| backed()) else {
        return Ok(());
    };
    match area.overwritten(whole) {
        Ok(()) => Err(format!("{why}; the root area is written back")),
        Err(back) => Err(format!(
            "{why}; the root area is unknown, since its way back failed: {back}"
        )),
    }
}

fn brought_back(
    lock: &mut crate::bind::OwnerLock,
    rest: &Rest<'_>,
    laid: (&LocalRecord, &super::authority::Assigned),
    disks: &Disks<'_>,
    node: &Node<'_>,
) -> Result<Value, (i32, String)> {
    let refused = |why: String| (2, why);
    let failed = |why: String| (1, why);
    let (dir, base) = (rest.dir, rest.base);
    let volume = laid.0.binding().volume.as_str();
    let kept = returns(rest, (&disks.serial, volume)).map_err(refused)?;
    presented(base, disks, volume).map_err(refused)?;
    if kept.is_none() && disks.reach == Reach::Attached {
        return Err(refused("no root record of the volume stands".to_owned()));
    }
    let name = record_name(RESTORED, rest.last);
    unstaged(dir, &[ASSIGNMENT_NAME, AUTHORITY_NAME, &name]).map_err(refused)?;
    let key = standing_key(lock).map_err(refused)?;
    let sha256 = match kept {
        Some(kept) => {
            let (_, bytes) = standing(dir, base)
                .and_then(|stood| {
                    stood
                        .filter(|(stood, _)| *stood == kept)
                        .ok_or("gone".to_owned())
                })
                .map_err(|why| refused(format!("the root record: {why}")))?;
            let disk = (base.device.as_path(), disks.serial.as_str());
            let (area, read) = (node.nodes.area(disk, true, base.limit_s)).map_err(refused)?;
            blank("the former disk", Ok(read)).map_err(refused)?;
            area.overwritten(&bytes).map_err(failed)?;
            Some(kept.sha256)
        }
        None => None,
    };
    relaid(lock, laid.0, (laid.1, &key)).map_err(|unlaid| failed(rewritten(&unlaid)))?;
    let value = json!({
        "form": FORM,
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": rest.last,
        "serial": disks.serial,
        "volume": volume,
        "root": sha256.map(|sha256| json!({"bytes": ROOT_BYTES, "sha256": sha256})),
    });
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
        let rest = match rested(&lock.0, (&anchored, &base), &local, node) {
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

#[cfg(test)]
#[path = "root_tests.rs"]
mod root_tests;
