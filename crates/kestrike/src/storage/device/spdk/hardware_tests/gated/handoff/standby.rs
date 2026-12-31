//! The second host's start behind a landed handoff: what it holds the carried store to ahead of its tenure, and the record
//! `cell-successor.<ordinal>` that it leaves. The start is the product's restart of the host that the shard record names.
//! It takes nothing over: no mark, no nomination and no fence of a predecessor stand behind it.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::{opening, record_name};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::rules::Opening;
use super::super::commands::launched_start;
use super::super::instants::{line, recorded};
use super::super::successor::{self, CARRIED, Stated, Taking, digests};
use super::records::transferred;
use crate::failover::poll::Holder;
use crate::failover::records::{AttachmentEvent, ShardRecord, VolumeRecord};
use crate::storage::store::{Client, Key, Store, WatermarkLog};

/// The kind of the record's name, and the start that it states.
const KIND: &str = "successor";
const START: &str = "handoff";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    name: String,
    sha256: String,
}

/// The former by its tenure's session, as the carried store's checkpoint names it, and by the instance that the volume's
/// record binds for the owner ahead of the transfer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Former {
    pub(super) instance: String,
    pub(super) session: u64,
}

/// The record of the second host's start. `carried` lists the store's files as the start found them. `former` is null
/// where the start refused the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Succeeded {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    start: String,
    store: String,
    carried: Vec<File>,
    pub(super) former: Option<Former>,
    host: u64,
    pub(super) instance: String,
    open: String,
    reason_code: String,
    pub(super) session: Option<u64>,
}

/// What a tenure behind a handoff keeps between its admission and its record.
#[derive(Default)]
pub(crate) struct Standing {
    carried: RefCell<Vec<File>>,
    former: RefCell<Option<Former>>,
}

/// What the second host's owner starts with.
pub(super) fn taking() -> Taking {
    Taking::new(None, Rc::new(successor::wall_us)).handed()
}

impl Standing {
    /// `admitted` holds the carried store in the state directory `dir` to a landed transfer to `holder`: the shard record
    /// is one ([`transferred`]) of the tenure that its checkpoint names, over the bound volume, whose record binds the
    /// holder's instance to a live attach and enrolls the pair that this host issues as.
    ///
    /// # Errors
    ///
    /// What the store lacks.
    pub(crate) fn admitted<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        record: &ShardRecord,
        (holder, dir): (&Holder, &Path),
    ) -> Result<(), String> {
        let files = digests(dir)?.into_iter();
        let files = files.map(|(name, sha256)| File { name, sha256 });
        self.carried.replace(files.collect());
        let checkpoint = record.checkpoint.ok_or("the store names no checkpoint")?;
        transferred(record, checkpoint.session)?;
        if record.active != holder.volume {
            return Err("the shard record names another volume than the bound one".to_owned());
        }
        let read = client.read::<VolumeRecord>(Key::Volume(holder.volume));
        let volume = read.map_err(|error| format!("the volume record: {error:?}"))?;
        let volume = volume.value();
        let bound = (volume.latest(holder.host)).and_then(|(_, event)| event.instance);
        if bound != Some(holder.instance) || volume.enrolled(holder.host) != Some(successor::pair())
        {
            return Err("the volume record enrolls no pair of this host's instance".to_owned());
        }
        let other = |event: &&AttachmentEvent| event.host != holder.host;
        let former = (volume.events.iter().rev().find(other)).and_then(|event| event.instance);
        let former = former.ok_or("the volume record binds no instance of the former")?;
        self.former.replace(Some(Former {
            instance: former.as_str().to_owned(),
            session: checkpoint.session,
        }));
        Ok(())
    }

    /// The text of the record of the start that `stated` names.
    pub(crate) fn line(&self, stated: &Stated<'_>) -> String {
        line(&Succeeded {
            form: FORM,
            run: stated.run.to_owned(),
            cycle: stated.cycle,
            ordinal: stated.ordinal,
            start: START.to_owned(),
            store: CARRIED.to_owned(),
            carried: self.carried.borrow().clone(),
            former: self.former.borrow().clone(),
            host: successor::host().get(),
            instance: stated.instance.to_owned(),
            open: stated.open.to_owned(),
            reason_code: stated.code.to_owned(),
            session: stated.session.map(|(_, session)| session),
        })
    }
}

/// `stated` is the record of the start `ordinal`, which is of a start behind a handoff and states the open `open`. Beside
/// an accepted open it names the former, a carried store and a warm start at the attempt directly above the transfer's:
/// the start's own acknowledged bump.
///
/// # Errors
///
/// The record's name with what it lacks.
pub(super) fn stated(base: &Base, ordinal: u64, open: &Opening) -> Result<Succeeded, String> {
    let name = record_name(KIND, ordinal);
    let named = |why: &str| format!("{name}: {why}");
    let record = recorded::<Succeeded>(&base.state, KIND, ordinal, base)?;
    let record = record.ok_or_else(|| named("it is absent"))?;
    if (record.start.as_str(), record.store.as_str()) != (START, CARRIED) {
        return Err(named("it is of no start behind a handoff"));
    }
    if (record.open.as_str(), &record.reason_code) != (open.open.word(), &open.reason_code) {
        return Err(named("it states another open than the open record"));
    }
    if open.open == Opened::Refused {
        return Ok(record);
    }
    // The transfer and this start's bump each raise the attempt once, and a session rises by two for each.
    let own = (record.former.as_ref()).and_then(|former| former.session.checked_add(4));
    let warm = open.open == Opened::Warm && !record.carried.is_empty();
    match warm && own.is_some() && own == record.session && record.session == open.session {
        true => Ok(record),
        false => Err(named(
            "it states no warm start at the attempt above a landed transfer",
        )),
    }
}

/// `succeeded` reads the record that the start behind the ordinal `before` left, beside its open record. Its exit is the
/// start's own behind a launch that returned 0.
pub(super) fn succeeded(base: &Base, before: u64) -> i32 {
    let read = launched_start(&base.state, before).and_then(|ordinal| {
        let open = opening(&base.state, ordinal, base)?;
        let (open, _) = open.ok_or_else(|| record_name("open", ordinal) + " is absent")?;
        stated(base, ordinal, &open)
    });
    match read {
        Ok(_) => 0,
        Err(why) => {
            told(format_args!("the successor's record: {why}"));
            1
        }
    }
}
