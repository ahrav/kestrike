//! The second host's start behind a handoff: what it holds the carried store to ahead of its tenure, and the record
//! `cell-successor.<ordinal>` that it leaves. Behind a landed transfer the start is the product's restart of the host that
//! the shard record names. Behind a refused one the record names this host the standby, and the start waits as the
//! product's named standby does until the gated owner ends that wait with a refused open. It takes nothing over: no mark,
//! no nomination and no fence of a predecessor stand behind it.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::super::super::cell::exercise::record_name;
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::rules::Opening;
use super::super::instants::{line, recorded};
use super::super::owner::PARKING;
use super::super::successor::{self, CARRIED, Stated, Taking};
use super::records::{File, files, landed};
use crate::failover::poll::Holder;
use crate::failover::records::{AttachmentEvent, ShardRecord, VolumeRecord};
use crate::soak::store::HOST;
use crate::storage::store::{Client, Key, Store, WatermarkLog};

/// The kind of the record's name, and the start that it states.
pub(super) const KIND: &str = "successor";
const START: &str = "handoff";

/// The former by its tenure's session, as the carried store's checkpoint names it, and by the instance that the volume's
/// record binds for the first host ahead of the transfer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Former {
    pub(super) instance: String,
    pub(super) session: u64,
}

/// The record of the second host's start. `carried` lists the store's files as the start found them. `former` is null
/// where the start refused the store, and where it was admitted to the wait of a named standby. `waited` states that the
/// product's wait of that standby ran: its first view period, at which the gated owner ends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Succeeded {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    start: String,
    store: String,
    pub(super) carried: Vec<File>,
    pub(super) former: Option<Former>,
    pub(super) waited: bool,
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
    waited: Rc<Cell<bool>>,
}

/// What the second host's owner starts with.
pub(super) fn taking() -> Taking {
    Taking::new(None, Rc::new(successor::wall_us)).handed()
}

impl Standing {
    /// `admitted` holds the carried store in the state directory `dir` to a transfer to `holder`: the shard record has one
    /// of its two forms ([`landed`]) for the tenure that its checkpoint names, over the bound volume, whose record binds the
    /// holder's instance to a live attach and enrolls the pair that this host issues as. Behind a landed one the start is
    /// the owner's. The other form admits it to the wait of a named standby, and names no former.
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
        self.carried.replace(files(dir)?);
        let checkpoint = record.checkpoint.ok_or("the store names no checkpoint")?;
        let lands = landed(record, checkpoint.session)?;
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
        if !lands {
            // The owner calls the hook at a view period of its wait and at one of a park. A named standby stopped ahead of its
            // wait ends with neither.
            let waited = Rc::clone(&self.waited);
            PARKING.with(|hook| *hook.borrow_mut() = Some(Box::new(move || waited.set(true))));
            return Ok(());
        }
        let other = |event: &&AttachmentEvent| event.host.get() == HOST;
        let former = (volume.events.iter().rev().find(other)).and_then(|event| event.instance);
        let former = former.ok_or("the volume record binds no instance of the former")?;
        self.former.replace(Some(Former {
            instance: former.as_str().to_owned(),
            session: checkpoint.session,
        }));
        Ok(())
    }

    /// The text of the record of the start that `stated` names. The start's owner has ended its wait by then.
    pub(crate) fn line(&self, stated: &Stated<'_>) -> String {
        PARKING.with(|hook| drop(hook.borrow_mut().take()));
        line(&Succeeded {
            form: FORM,
            run: stated.run.to_owned(),
            cycle: stated.cycle,
            ordinal: stated.ordinal,
            start: START.to_owned(),
            store: CARRIED.to_owned(),
            carried: self.carried.borrow().clone(),
            former: self.former.borrow().clone(),
            waited: self.waited.get(),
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
