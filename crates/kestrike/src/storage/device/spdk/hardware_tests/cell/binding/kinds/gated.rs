//! The commands of the gated owner are left out of this tree, since `gated/` is empty in it. What holds a cycle's
//! stated words to its records stands as sealed.

use std::path::Path;

use super::super::super::commands::Var;
use super::super::super::exercise::{end_status, held, identity_serial, last_start, opening, record_name};
use super::super::super::inputs::{Base, Reader};
use super::super::super::measure::Steps;
use super::super::super::owner::Opened;
use super::super::Binder;
use super::{KIND, Local, SERIAL};

const RESTART_PLAYED: &str = "restart-attach";

pub(super) fn run(case: &str, _: fn(Var<'_>) -> i32) -> ! {
    panic!("gated_{case} is left out of this tree")
}

pub(super) fn prepare_command(_: Var<'_>) -> i32 {
    2
}

pub(super) fn start_command(_: Var<'_>) -> i32 {
    2
}

pub(super) fn owner_command(_: Var<'_>) -> i32 {
    2
}

pub(super) fn fill_command(_: Var<'_>) -> i32 {
    2
}

pub(super) fn kill_command(_: Var<'_>) -> i32 {
    2
}

pub(super) fn reuse_command(_: Var<'_>) -> i32 {
    2
}

pub(super) fn check_command(_: Var<'_>) -> i32 {
    2
}

pub(super) fn kind_stated(var: Var<'_>) -> Result<(), String> {
    let unstated = |name: String| format!("{name}: nvme or hdd, stated at each step of the cycle");
    let kind = Reader(var).set(KIND).map_err(unstated)?;
    kind.map(drop).ok_or_else(|| unstated(Reader::name(KIND)))
}

pub(super) fn held_to_cycle(var: Var<'_>, base: &Base, binder: Binder) -> Result<(), String> {
    kind_stated(var)?;
    let local = Local::of(var, binder)?;
    if identity_serial(local.state_dir(), base)? != local.stated.serial {
        return Err(
            "the state directory's device has another serial than the stated one".to_owned(),
        );
    }
    let recorded = local.recorded()?;
    match recorded {
        Some(_) => Ok(()),
        None => handed_back(local.state_dir(), base),
    }?;
    restart_by_cache(local.state_dir(), base)
}

fn handed_back(dir: &Path, base: &Base) -> Result<(), String> {
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    let refused =
        opening(dir, last, base)?.is_some_and(|(opening, _)| opening.open == Opened::Refused);
    if refused || end_status(dir, last, base)?.is_some() {
        return Ok(());
    }
    Err("the state directory holds no mappings record, which this cycle's start writes".to_owned())
}

pub(super) fn restart_by_cache(dir: &Path, base: &Base) -> Result<(), String> {
    let last =
        last_start(dir).map_err(|error| format!("the state directory: {:?}", error.kind()))?;
    let Some(start) = held(dir, "gated", last, base)? else {
        return Ok(());
    };
    let name = record_name("gated", last);
    let played = start["played"].as_array();
    let played = played.ok_or_else(|| format!("{name} states no list of its plays"))?;
    match played.iter().any(|play| play == RESTART_PLAYED) {
        true => Err(format!(
            "{name} states {RESTART_PLAYED} among its plays: the rig's own bind gave the restart its driver, \
             and a restart of these cases attaches through the cache"
        )),
        false => Ok(()),
    }
}
