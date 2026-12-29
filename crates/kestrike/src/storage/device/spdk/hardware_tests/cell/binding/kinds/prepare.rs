use super::super::super::super::gated::authority::prepare_single_command as lay;
use super::super::super::commands::{Var, once_each, usage};
use super::super::super::inputs::Reader;
use super::super::super::tools::{children_awaited, limits_as_errors};
use super::super::Host;
use super::{KIND, SERIAL, Stated, VOLUME, labelled};
use crate::bind::{DeviceKind, SerialRule, identity_reach};
use crate::failover::records::Reach;

const NOTE: &str = "\
The shared usage text names the gated cases of kind ebs. These entries run the gated owner and the crash
exercise's commands on a local NVMe disk (kind nvme) or an st1 volume (kind hdd, with no stated serial): run
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::binding::kinds::gated_<case> --nocapture
with that text's variables, the gated guide's and the three of the kind's own entries: KESTRIKE_CELL_VOLUME,
KESTRIKE_CELL_SERIAL and KESTRIKE_CELL_KIND. The gated guide states the cases under \"The cases on a disk
that one host reaches\".";

pub(super) fn prepare_command(var: Var<'_>) -> i32 {
    prepare_each(var, &Host::system(), lay)
}

/// Kind `ebs` names its volume by the volume ID alone and lays the record of shared reach.
pub(super) fn prepare_each(var: Var<'_>, host: &Host, lay: impl Fn(Var<'_>, Reach) -> i32) -> i32 {
    let var: Var<'_> = &once_each(var, vec![Reader::name(KIND)]);
    match Reader(var).set(KIND) {
        Ok(Some(kind)) if kind == super::super::KIND => lay(var, Reach::Shared),
        _ => prepare_by(var, host, lay),
    }
}

pub(super) fn kind_stated(var: Var<'_>) -> Result<(), String> {
    let unstated = |name: String| format!("{name}: nvme or hdd, stated at each step of the cycle");
    let kind = Reader(var).set(KIND).map_err(unstated)?;
    kind.map(drop).ok_or_else(|| unstated(Reader::name(KIND)))
}

pub(super) fn prepare_by(var: Var<'_>, host: &Host, lay: impl Fn(Var<'_>, Reach) -> i32) -> i32 {
    let var: Var<'_> = &once_each(var, vec![Reader::name(KIND)]);
    let stated = match kind_stated(var).and_then(|()| Stated::read(var, host)) {
        Ok(stated) => stated,
        Err(why) => return usage(&why),
    };
    if (stated.kind, stated.rule) == (DeviceKind::Hdd, SerialRule::Stated) {
        let serial = Reader::name(SERIAL);
        return usage(&format!(
            "kind hdd with {serial}: these cases run on a local NVMe disk and on an st1 volume alone"
        ));
    }
    if let Err(why) = super::super::super::counted::owner_worded(var) {
        return usage(&why);
    }
    let volume = Reader::name(VOLUME);
    let stated_volume = |name: &str| match name == volume {
        true => Some(stated.volume.clone().into()),
        false => var(name),
    };
    lay(&stated_volume, identity_reach(stated.kind, stated.pci))
}

pub(super) fn run(case: &str, command: fn(Var<'_>) -> i32) -> ! {
    super::super::super::said::entered();
    let _labelled = labelled(&|name| std::env::var_os(name));
    let status = match limits_as_errors().and_then(|()| children_awaited()) {
        Ok(()) => command(&|name| std::env::var_os(name)),
        Err(reason) => {
            let usage = super::super::super::exercise::USAGE;
            super::super::super::said::written(&format_args!("cell: {reason}\n{usage}"));
            2
        }
    };
    if status == 2 {
        super::super::super::said::written(&NOTE.replace("<case>", case));
    }
    std::process::exit(status)
}
