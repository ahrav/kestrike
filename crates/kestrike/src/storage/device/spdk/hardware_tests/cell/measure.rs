//! The ignored case `measure`: inputs, identity and bind, the tape, five phases, release, the judge and `RECORD`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileExt, FileTypeExt, OpenOptionsExt};
use std::path::Path;
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::device::{Spdk, authorities, bound, finish, no_iommu_allowed};
use super::inputs::{Inputs, USAGE, Workload};
use super::phases::{Plan, Ran, five_phases};
use super::record::{Binding, Ended, Provenance, Released, binding, ended, identity};
use super::state;
use super::tape::Tape;
use super::tools::{judged, sha256, sha256_of, taped};
use crate::bind::{
    BindRequest, Binder, Host, Mappings, SysfsKernel, VfioPosture, WcManifest, mappings_path,
    prepare_state_dir, serial_of,
};
use crate::storage::owner_fixture::TestPlatform;

const KERNEL_DRIVER: &str = "nvme";
const BLOCK: usize = 4096;
const NODE_POLL: Duration = Duration::from_millis(50);
const OPENS: usize = 3;

fn clock_us() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC).map(|ticks| ticks / 1_000)
}

fn load() -> Option<String> {
    let text = fs::read_to_string(super::record::LOAD_SOURCE).ok()?;
    let figures: Vec<&str> = text.split(' ').take(3).collect();
    (figures.len() == 3).then(|| figures.join(" "))
}

fn tagged(tag: &str, text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = write!(out, "\n{tag} {text}\n").and_then(|()| out.flush());
}

fn usage(why: &str) -> i32 {
    eprintln!("measure: {why}\n{USAGE}");
    2
}

struct Device {
    serial: String,
    namespace: String,
    size: u64,
    step: Binding,
}

fn device(inputs: &Inputs, host: &Host) -> Result<Device, String> {
    let namespace = (inputs.device.file_name())
        .and_then(|name| name.to_str())
        .ok_or("the device's name")?
        .to_owned();
    let path = mappings_path(&inputs.state);
    let recorded = match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        _ => Some(Mappings::read(&path).map_err(|error| format!("the mappings file: {error:?}"))?),
    };
    let nvme = recorded
        .as_ref()
        .map(|mappings| (mappings.nvme.as_ref()).ok_or("the mappings file records no volume"));
    let nvme = nvme.transpose()?;
    let current = match &recorded {
        None => None,
        Some(mappings) => {
            let (instance, boot) = host.instance_and_boot().ok_or("the host's identity")?;
            Some(mappings.check_current(&instance, &boot).is_ok())
        }
    };
    let kernel = nvme.is_some_and(|nvme| host.driver(&nvme.bdf).as_deref() == Some(KERNEL_DRIVER));
    let step = binding(current, kernel);
    if let (Binding::Reuse, Some(nvme)) = (step, nvme) {
        let serial = serial_of(&nvme.volume).ok_or("the recorded volume's ID")?;
        return Ok(Device {
            serial,
            namespace,
            size: nvme.capacity,
            step,
        });
    }
    let sysfs = Path::new("/sys/block")
        .join(&namespace)
        .join("device/serial");
    let serial = fs::read_to_string(sysfs).map_err(|error| format!("the serial: {error}"))?;
    let serial = serial.trim().to_owned();
    let controller = host
        .resolve(&serial)
        .map_err(|error| format!("the controller: {error:?}"))?;
    if controller.namespace != namespace {
        return Err(format!("the serial resolves to {}", controller.namespace));
    }
    Ok(Device {
        serial,
        namespace,
        size: controller.capacity,
        step,
    })
}

fn bind(inputs: &Inputs, device: &Device, binder: &Binder<SysfsKernel>) -> Result<(), String> {
    match device.step {
        Binding::Reuse => return Ok(()),
        Binding::Refuse => {
            return Err(
                "the mappings file is of another boot and the controller is off its kernel driver"
                    .to_owned(),
            );
        }
        Binding::RemoveThenBind => {
            state::remove(&inputs.state, "mappings")
                .map_err(|error| format!("mappings: {error}"))?;
        }
        Binding::Bind => {}
    }
    let manifest = WcManifest::read(&inputs.wc_manifest)
        .map_err(|error| format!("the write-combining manifest: {error:?}"))?;
    let digits = (serial_of(&device.serial).as_deref())
        .and_then(|serial| serial.strip_prefix("vol").map(str::to_owned))
        .ok_or("the volume's ID")?;
    let volume = format!("vol-{digits}");
    let request = BindRequest {
        volume: Some(&volume),
        eni: None,
        posture: VfioPosture {
            allow_no_iommu: no_iommu_allowed(),
        },
        wc: &manifest,
        others: &[],
    };
    binder
        .bind(&request)
        .map(drop)
        .map_err(|error| format!("bind: {error}"))
}

fn tenures(inputs: &Inputs, serial: &str, plan: &Plan, tape: &Tape) -> Result<Ran, String> {
    let (mut lock, env) = bound(&inputs.state).map_err(|refused| refused.code)?;
    let authorities = authorities(&mut lock, 2 * OPENS);
    let arena = plan.shape.arena(TestPlatform::linux());
    let guard = AbortOnUnwind;
    let mut rig = Spdk {
        lock: &lock,
        env: &env,
        arena: &arena,
        registration: None,
        authorities,
        serial: serial.to_owned(),
        bytes: plan.shape.bytes,
    };
    let ran = five_phases(&mut rig, &inputs.state, plan, tape, clock_us);
    let idle = rig.registration.is_none();
    drop(rig);
    drop(guard);
    if !idle {
        std::mem::forget((env, arena));
        return Err(format!("a driver stayed attached; cut {:?}", ran.cut));
    }
    match finish(env, arena) {
        Ok(()) => Ok(ran),
        Err(error) => Err(format!("{error}; cut {:?}", ran.cut)),
    }
}

fn kernel_read(device: &Path, limit_us: u64) -> Result<String, String> {
    let file = loop {
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECT)
            .open(device);
        match opened {
            Ok(file)
                if file
                    .metadata()
                    .is_ok_and(|meta| meta.file_type().is_block_device()) =>
            {
                break file;
            }
            _ if clock_us().is_some_and(|now| now < limit_us) => std::thread::sleep(NODE_POLL),
            _ => return Err("the block node did not open inside the limit".to_owned()),
        }
    };
    let mut buffer = vec![0u8; 2 * BLOCK];
    let at = buffer.as_ptr().align_offset(BLOCK);
    Ok(match file.read_exact_at(&mut buffer[at..at + BLOCK], 0) {
        Ok(()) => "ok".to_owned(),
        Err(error) => format!("{:?}", error.kind()),
    })
}

fn release(inputs: &Inputs, binder: &Binder<SysfsKernel>, limit_us: u64) -> Released {
    if let Err(error) = binder.release(&[]) {
        return Released {
            release: Err(format!("release: {error}")),
            kernel_read: None,
        };
    }
    match kernel_read(&inputs.device, limit_us) {
        Ok(read) => Released {
            release: Ok(()),
            kernel_read: Some(read),
        },
        Err(error) => Released {
            release: Err(error),
            kernel_read: None,
        },
    }
}

pub(crate) fn finished(inputs: &Inputs, ended: &Ended) -> i32 {
    let line = ended.record.to_string();
    let synced = state::publish(
        &inputs.state,
        super::record::RECORD,
        format!("{line}\n").as_bytes(),
    );
    for measure in &ended.measures {
        let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
        tagged(tag, text);
    }
    tagged("RECORD", &line);
    match synced {
        Ok(()) => ended.exit,
        Err(error) => {
            eprintln!("measure: the record was not synced: {error}");
            1
        }
    }
}

fn command(var: &dyn Fn(&str) -> Option<String>) -> i32 {
    let inputs = match Inputs::read(var) {
        Ok(inputs) => inputs,
        Err(name) => return usage(&name),
    };
    let Some(limit_us) =
        clock_us().and_then(|first| first.checked_add(inputs.limit_s.checked_mul(1_000_000)?))
    else {
        return usage("the clock");
    };
    let Ok(bytes) = fs::read(&inputs.workload) else {
        return usage("KESTRIKE_CELL_WORKLOAD");
    };
    let workload = match Workload::parse(&bytes) {
        Ok(workload) => workload,
        Err(error) => return usage(&format!("KESTRIKE_CELL_WORKLOAD: {error}")),
    };
    if !workload.seeds.contains(&inputs.seed) {
        return usage("KESTRIKE_CELL_SEED");
    }
    let Some(plan) = workload.plan(&inputs.run, inputs.bytes, limit_us) else {
        return usage("KESTRIKE_CELL_WORKLOAD: a figure past the address space");
    };
    if inputs.bytes != workload.volume_bytes() || plan.shape.layout().is_err() {
        return usage("KESTRIKE_CELL_BYTES");
    }
    let host = Host::system();
    // SAFETY: The `geteuid` contract permits an unconditional call.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("measure runs as root in the host's PID namespace");
    }
    if let Err(error) = prepare_state_dir(&inputs.state, 0) {
        return usage(&format!("KESTRIKE_CELL_STATE: {error}"));
    }
    let device = match device(&inputs, &host) {
        Ok(device) => device,
        Err(error) => return usage(&format!("KESTRIKE_CELL_DEVICE: {error}")),
    };
    if inputs
        .bytes
        .checked_add(BLOCK as u64)
        .is_none_or(|end| end > device.size)
    {
        return usage("KESTRIKE_CELL_BYTES");
    }
    let line = identity(&inputs, &device.serial, &device.namespace);
    match state::read(&inputs.state, super::record::IDENTITY) {
        Ok(Some(held)) if held == line => {}
        Ok(None) => {
            if let Err(error) =
                state::publish(&inputs.state, super::record::IDENTITY, line.as_bytes())
            {
                return usage(&format!("KESTRIKE_CELL_STATE: {error}"));
            }
        }
        Ok(Some(_)) => {
            return usage("the state directory is of another run, cycle, size or device");
        }
        Err(error) => return usage(&format!("KESTRIKE_CELL_STATE: {error}")),
    }

    let workload_sha256 = sha256_of(&bytes);
    let mut provenance = Provenance {
        executable_sha256: std::env::current_exe()
            .ok()
            .and_then(|path| sha256(&path).ok()),
        tools_sha256: sha256(&inputs.tools).ok(),
        workload_sha256: workload_sha256.clone(),
        samples_sha256: None,
        load_start: load(),
        load_end: None,
        limit_reached: false,
    };
    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: inputs.state.clone(),
    };
    let mut now = clock_us;
    let ran = bind(&inputs, &device, &binder).map(|()| {
        let tape = taped(
            &inputs,
            (&workload.kind, &workload_sha256),
            (&mut now, limit_us),
        );
        let ran = tape.and_then(|tape| tenures(&inputs, &device.serial, &plan, &tape));
        (ran, release(&inputs, &binder, limit_us))
    });
    let (ran, released) = match ran {
        Ok((ran, released)) => (ran, released),
        Err(error) => (
            Err(error),
            Released {
                release: Err("no bind stood".to_owned()),
                kernel_read: None,
            },
        ),
    };
    let samples = inputs.state.join(super::record::SAMPLES);
    if let Ok(ran) = &ran {
        let text = ran.samples.text();
        if state::publish(&inputs.state, super::record::SAMPLES, text.as_bytes()).is_ok() {
            provenance.samples_sha256 = Some(sha256_of(text.as_bytes()));
        }
    }
    provenance.load_end = load();
    provenance.limit_reached = clock_us().is_none_or(|now| now >= limit_us);
    let published = provenance.samples_sha256.is_some();
    let judge = |_: &str| match published {
        true => judged(&inputs, &samples, (&mut now, limit_us)),
        false => Err("the samples file was not published".to_owned()),
    };
    let ended = ended(
        (&inputs, &workload.kind),
        ran.as_ref().map_err(Clone::clone),
        released,
        judge,
        provenance,
    );
    finished(&inputs, &ended)
}

/// The measured run on a bound EBS volume; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a bound or bindable EBS volume and the KESTRIKE_CELL_* variables of the usage text"]
fn measure() {
    std::process::exit(command(&|name| std::env::var(name).ok()));
}
