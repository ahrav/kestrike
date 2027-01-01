use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::binder::{Last, Trusted, followed};
use super::eni::is_eni_id;
use super::held_directory::HeldDirectory;
use super::host::{Host, InstanceMark, Kernel, volume_id_of};
use super::mappings::{MAPPINGS_NAME, Mappings, MappingsError, canonical_bdf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    state_dir: PathBuf,
    address: String,
    devices: Devices,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Devices {
    Volume { volume: String, eni: Option<String> },
    Function(String),
}

impl Asked {
    pub fn new(
        state_dir: PathBuf,
        volume: Option<&str>,
        address: &str,
        eni: Option<&str>,
    ) -> Result<Self, &'static str> {
        let named = |volume| {
            volume_id_of(volume).ok_or("--volume is no volume ID, as vol-0123456789abcdef0")
        };
        let volume = volume.map(named).transpose()?;
        if !canonical_bdf(address) {
            return Err("--address is no PCI address, as 0000:00:1f.0");
        }
        if eni.is_some_and(|eni| !is_eni_id(eni)) {
            return Err("--eni is no ENI ID, as eni-0123456789abcdef0");
        }
        let devices = match (volume, eni.map(str::to_owned)) {
            (Some(volume), eni) => Devices::Volume { volume, eni },
            (None, Some(eni)) => Devices::Function(eni),
            (None, None) => return Err("--volume or --eni is required"),
        };
        Ok(Self {
            state_dir,
            address: address.to_owned(),
            devices,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sysfs<'p> {
    Link(&'p Path),
    Text(&'p Path),
}

pub fn bounded(kernel: &impl Kernel, read: Sysfs<'_>) -> io::Result<String> {
    let utf8 = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .ok_or(io::ErrorKind::InvalidInput)
    };
    match read {
        Sysfs::Link(path) => kernel.run("readlink", &["-v", "--", &utf8(path)?], ""),
        Sysfs::Text(path) => kernel.run("cat", &["--", &utf8(path)?], ""),
    }
}

fn one_line(text: &str) -> String {
    text.trim_end()
        .chars()
        .map(|each| if each.is_control() { '?' } else { each })
        .collect()
}

fn field(value: &str) -> String {
    let odd = |each: char| each.is_whitespace() || each.is_control() || matches!(each, '=' | '"');
    if value.is_empty() || value.chars().any(odd) {
        format!("{value:?}")
    } else {
        value.to_owned()
    }
}

fn shown(read: io::Result<String>) -> String {
    match read {
        Ok(text) => field(text.strip_suffix('\n').unwrap_or(&text)),
        Err(error) if error.kind() == io::ErrorKind::TimedOut => {
            format!(
                "no answer inside the read's bound: {}",
                one_line(&error.to_string())
            )
        }
        Err(error) => format!("unread: {}", one_line(&error.to_string())),
    }
}

fn said(out: &mut impl Write, line: &str) -> io::Result<()> {
    out.write_all(format!("{line}\n").as_bytes())?;
    out.flush()
}

fn device(
    host: &Host,
    bdf: &str,
    recorded: Option<InstanceMark>,
    sysfs: &impl Fn(Sysfs<'_>) -> io::Result<String>,
    out: &mut impl Write,
) -> io::Result<()> {
    let pci = host.pci(bdf);
    let link = pci.join("driver");
    let driver = shown(host.kernel(&link).and_then(|own| sysfs(Sysfs::Link(own))));
    said(out, &format!("{bdf} driver: {driver}"))?;
    let attribute = pci.join("driver_override");
    let held = shown(
        host.kernel(&attribute)
            .and_then(|own| sysfs(Sysfs::Text(own))),
    );
    said(out, &format!("{bdf} override: {held}"))?;
    let function = match (recorded, host.instance_mark(bdf)) {
        (None, _) => "unstated: the record states no mark",
        (Some(_), None) => "unread: the host shows no mark",
        (Some(recorded), Some(shown)) if shown == recorded => "the one that the bind moved",
        (Some(_), Some(_)) => "another one than the bind moved",
    };
    said(out, &format!("{bdf} function: {function}"))
}

pub fn record_reads(
    host: &Host,
    asked: &Asked,
    sysfs: impl Fn(Sysfs<'_>) -> io::Result<String>,
    out: &mut impl Write,
) -> io::Result<()> {
    let dir = asked.state_dir.as_path();
    if !dir.is_absolute() {
        return said(
            out,
            &format!("record: refused: {dir:?} is no absolute path"),
        );
    }
    let owner = match fs::metadata(host.proc.join("thread-self")) {
        Ok(caller) => caller.uid(),
        Err(error) => return said(out, &format!("record: refused: the caller's user: {error}")),
    };
    let walked = Trusted::read(owner)
        .map_err(|_| (dir.to_owned(), None))
        .and_then(|owners| match owners.judged(dir) {
            Ok((_, judged)) => Ok((owners, judged)),
            Err(refused) => Err((refused.path, refused.cause)),
        });
    let (owners, judged) = match walked {
        Ok(walked) => walked,
        Err((path, Some(cause))) => {
            return said(
                out,
                &format!(
                    "record: refused: {path:?} could not be examined: {}",
                    one_line(&cause.to_string())
                ),
            );
        }
        Err((path, None)) => {
            return said(
                out,
                &format!(
                    "record: refused: {path:?} fails the state directory's check of owner, mode and file system"
                ),
            );
        }
    };
    // The record is read below the directory the walk judged, whatever `dir` names behind the walk. The
    // kernel resolves `dir` once as well, as the open of it did: the walk passes a link that the kernel
    // follows for nobody.
    let held = followed(dir, Last::Followed).and_then(|_| HeldDirectory::duplicate(judged.as_fd()));
    let held = match held {
        Ok(held) => held,
        Err(error) => {
            return said(out, &format!("record: unread: opening {dir:?}: {error}"));
        }
    };
    let read = |rule: &dyn Fn(&fs::Metadata) -> bool| {
        Mappings::read_in_where(&held, MAPPINGS_NAME.as_ref(), rule)
    };
    let record = match owners.ruled(&dir.join(MAPPINGS_NAME), read) {
        Ok(record) => record,
        Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            return said(
                out,
                &format!("record: none: {dir:?} holds no mappings record"),
            );
        }
        Err(error) => return said(out, &format!("record: unread: {error:?}")),
    };
    let nvme = record.nvme.as_ref();
    let eni = record.eni.as_ref().map(|bound| &bound.eni);
    let or_none = |value: Option<&str>| value.map_or("none".to_owned(), field);
    said(
        out,
        &format!(
            "record: instance={} boot={} nvme.volume={} nvme.bdf={} eni.id={} eni.bdf={}",
            field(&record.instance),
            field(&record.boot),
            or_none(nvme.map(|bound| bound.volume.as_str())),
            or_none(nvme.map(|bound| bound.bdf.as_str())),
            or_none(eni.map(|bound| bound.id.as_str())),
            or_none(eni.map(|bound| bound.bdf.as_str())),
        ),
    )?;
    let Some((instance, boot)) = host.shown_instance_and_boot() else {
        return said(
            out,
            "host: the instance ID or the boot ID is unread: no read of a device",
        );
    };
    said(out, &format!("boot now: {}", field(&boot)))?;
    match record.check_current(&instance, &boot) {
        Ok(()) => {}
        Err(MappingsError::Boot) => {
            return said(out, "record: of another boot: no read of a device");
        }
        Err(_) => return said(out, "record: of another instance: no read of a device"),
    }
    let elsewhere = |bdf: &str| {
        format!(
            "record: names address {}, not {}: no read of a device",
            bdf, asked.address
        )
    };
    let (volume, given) = match &asked.devices {
        Devices::Volume { volume, eni } => (volume, eni.as_deref()),
        Devices::Function(given) => {
            let Some(bound) = eni else {
                return said(out, "record: names no ENI: no read of a device");
            };
            if &bound.id != given {
                let named = field(&bound.id);
                let line = format!("record: names ENI {named}, not {given}: no read of a device");
                return said(out, &line);
            }
            if bound.bdf != asked.address {
                return said(out, &elsewhere(&bound.bdf));
            }
            device(host, &bound.bdf, record.marks.eni, &sysfs, out)?;
            return match nvme {
                Some(nvme) => said(
                    out,
                    &format!(
                        "record: names volume {}, and no volume was given: no read of its device",
                        field(&nvme.volume)
                    ),
                ),
                None => Ok(()),
            };
        }
    };
    let Some(nvme) = nvme else {
        return said(out, "record: names no volume: no read of a device");
    };
    if &nvme.volume != volume {
        return said(
            out,
            &format!(
                "record: names volume {}, not {}: no read of a device",
                field(&nvme.volume),
                volume
            ),
        );
    }
    if nvme.bdf != asked.address {
        return said(out, &elsewhere(&nvme.bdf));
    }
    device(host, &nvme.bdf, record.marks.nvme, &sysfs, out)?;
    match (eni, given) {
        (Some(bound), Some(given)) if given == bound.id => {
            device(host, &bound.bdf, record.marks.eni, &sysfs, out)
        }
        (Some(bound), _) => said(
            out,
            &format!(
                "record: names ENI {}, not the ENI given: no read of its device",
                field(&bound.id)
            ),
        ),
        (None, Some(_)) => said(out, "record: names no ENI: no read of its device"),
        (None, None) => Ok(()),
    }
}
