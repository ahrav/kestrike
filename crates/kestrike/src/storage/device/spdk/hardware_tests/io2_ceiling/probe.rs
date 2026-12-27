//! The volume that an admitted run takes: the probe of the device's name, and what the volume it finds is held to, ahead of the check of its kernel node.
//!
//! - GUARDED-SERIAL: the serial that is compared here and that the node's check looks for is read by [`serial_shown`], as that check reads it: over zeroed records, with the root of sysfs held open until the attribute's mount is compared with the root's.

use std::ffi::OsStr;

use super::super::cell::binding::OwnerLock;
use super::super::cell::inputs::Base;
use super::super::cell::measure::{Device, Reads, stale_step};
use super::super::cell::record::Binding;
use super::held::unmarked;
use super::node::{serial_admitted, serial_shown, volume_admitted};

/// The volume of `inputs`, read under the owner lock `lock` once the locked directory shows no stop mark that refuses the run. It has no binding on record and room for the span, and its serial is `named` where the caller names one.
///
/// # Errors
///
/// The refusal of the mark, of the probe or of the volume, behind its variable.
pub(super) fn probed(
    inputs: &Base,
    named: Option<&OsStr>,
    kind: &dyn Reads,
    lock: &OwnerLock,
) -> Result<Device, String> {
    let read = unmarked(kind.host(), |lock| device_by(inputs, kind, lock));
    let device = read(lock).map_err(|why| format!("KESTRIKE_CELL_DEVICE: {why}"))?;
    // For a binding of this boot the serial is the recorded one and none was read from the device, so a binding on record is refused ahead of the comparison of the serial.
    volume_admitted((device.step, device.size), inputs.bytes)?;
    serial_admitted(named, &device.serial)?;
    Ok(device)
}

/// The cell's probe as this entry needs it. [`probed`] reads the stop mark ahead of it and compares the serial behind it, so neither is asked for here. A volume that a mappings record of this boot names is returned as recorded, with sysfs unread: `probed` refuses every binding on record by its step.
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
