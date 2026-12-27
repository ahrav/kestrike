//! The probe of the volume at the device's name, ahead of the check of its kernel node.
//!
//! - GUARDED-SERIAL: the serial that the admission compares and the node's check looks for is read by [`serial_shown`], as that check reads it: over zeroed records, with the root of sysfs held open until the attribute's mount is compared with the root's.

use super::super::cell::binding::OwnerLock;
use super::super::cell::inputs::Base;
use super::super::cell::measure::{Device, Reads, stale_step};
use super::super::cell::record::Binding;
use super::held::unmarked;
use super::node::serial_shown;

/// The volume of `inputs`, read under the owner lock `lock` once the locked directory shows no stop mark that refuses the run.
///
/// # Errors
///
/// The refusal of the mark or of the probe, behind the device's variable.
pub(super) fn probed(inputs: &Base, kind: &dyn Reads, lock: &OwnerLock) -> Result<Device, String> {
    let read = unmarked(kind.host(), |lock| device_by(inputs, kind, lock));
    read(lock).map_err(|why| format!("KESTRIKE_CELL_DEVICE: {why}"))
}

/// The cell's probe as this entry needs it. [`probed`] has read the stop mark and the admission compares the serial, so neither is asked for here. A volume that a mappings record of this boot names is returned as recorded, with sysfs unread: the admission refuses every binding on record by its step, ahead of the comparison of the serial.
fn device_by(inputs: &Base, kind: &dyn Reads, lock: &OwnerLock) -> Result<Device, String> {
    let host = kind.host();
    let namespace = (inputs.device.file_name())
        .and_then(|name| name.to_str())
        .ok_or("the device's name")?
        .to_owned();
    let (instance, boot) = host.instance_and_boot().ok_or("the host's identity")?;
    let held = kind.held(lock, (&instance, &boot))?;
    let named = host.sys().join("block").join(&namespace);
    if let Some((nvme, true)) = &held {
        return Ok(Device {
            serial: nvme.serial().to_owned(),
            namespace,
            size: nvme.capacity(),
            step: Binding::Reuse,
            bound: Some(nvme.clone()),
            resolved: None,
            boot,
        });
    }
    let serial = serial_shown(host.sys(), &named.join("device/serial"));
    let serial = serial.ok_or("the serial is unreadable")?;
    let controller =
        (kind.resolved(&serial)).map_err(|error| format!("the controller: {error}"))?;
    if controller.namespace() != namespace {
        return Err(format!("the serial resolves to {}", controller.namespace()));
    }
    let step = match &held {
        None => Binding::Bind,
        Some((nvme, _)) => stale_step(host.on_kernel(controller.bdf()), nvme.serial() == serial),
    };
    Ok(Device {
        serial,
        namespace,
        size: controller.capacity(),
        step,
        bound: held.map(|(nvme, _)| nvme),
        resolved: Some(controller),
        boot,
    })
}
