use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::binder::private_state_dir;
use super::eni::is_eni_id;
use super::held_directory::HeldDirectory;
use super::host::{Host, Kernel, volume_id_of};
use super::mappings::{MAPPINGS_NAME, Mappings, MappingsError, canonical_bdf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    state_dir: PathBuf,
    volume: String,
    address: String,
    eni: Option<String>,
}

impl Asked {
    pub fn new(
        state_dir: PathBuf,
        volume: &str,
        address: &str,
        eni: Option<&str>,
    ) -> Result<Self, &'static str> {
        let volume =
            volume_id_of(volume).ok_or("--volume is no volume ID, as vol-0123456789abcdef0")?;
        if !canonical_bdf(address) {
            return Err("--address is no PCI address, as 0000:00:1f.0");
        }
        if eni.is_some_and(|eni| !is_eni_id(eni)) {
            return Err("--eni is no ENI ID, as eni-0123456789abcdef0");
        }
        Ok(Self {
            state_dir,
            volume,
            address: address.to_owned(),
            eni: eni.map(str::to_owned),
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

fn shown(read: io::Result<String>) -> String {
    match read {
        Ok(text) => one_line(&text),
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
    writeln!(out, "{line}")?;
    out.flush()
}

fn device(
    host: &Host,
    bdf: &str,
    sysfs: &impl Fn(Sysfs<'_>) -> io::Result<String>,
    out: &mut impl Write,
) -> io::Result<()> {
    let pci = host.pci(bdf);
    let driver = shown(sysfs(Sysfs::Link(&pci.join("driver"))));
    said(out, &format!("{bdf} driver: {driver}"))?;
    let held = shown(sysfs(Sysfs::Text(&pci.join("driver_override"))));
    said(out, &format!("{bdf} override: {held}"))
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
    if let Err(path) = private_state_dir(dir, owner) {
        return said(
            out,
            &format!(
                "record: refused: {path:?} fails the state directory's check of owner, mode and file system"
            ),
        );
    }
    let trusted = |entry: &fs::Metadata| {
        (entry.uid() == 0 || entry.uid() == owner) && entry.mode() & 0o022 == 0
    };
    let read = HeldDirectory::open(dir)
        .map_err(MappingsError::Io)
        .and_then(|held| Mappings::read_in_where(&held, MAPPINGS_NAME.as_ref(), trusted));
    let record = match read {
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
    let or_none = |value: Option<&str>| value.unwrap_or("none").to_owned();
    said(
        out,
        &format!(
            "record: instance={} boot={} nvme.volume={} nvme.bdf={} eni.id={} eni.bdf={}",
            record.instance,
            record.boot,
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
    said(out, &format!("boot now: {boot}"))?;
    match record.check_current(&instance, &boot) {
        Ok(()) => {}
        Err(MappingsError::Boot) => {
            return said(out, "record: of another boot: no read of a device");
        }
        Err(_) => return said(out, "record: of another instance: no read of a device"),
    }
    let Some(nvme) = nvme else {
        return said(out, "record: names no volume: no read of a device");
    };
    if nvme.volume != asked.volume {
        return said(
            out,
            &format!(
                "record: names volume {}, not {}: no read of a device",
                nvme.volume, asked.volume
            ),
        );
    }
    if nvme.bdf != asked.address {
        return said(
            out,
            &format!(
                "record: names address {}, not {}: no read of a device",
                nvme.bdf, asked.address
            ),
        );
    }
    device(host, &nvme.bdf, &sysfs, out)?;
    match eni {
        Some(bound) if asked.eni.as_deref() == Some(bound.id.as_str()) => {
            device(host, &bound.bdf, &sysfs, out)
        }
        Some(bound) => said(
            out,
            &format!(
                "record: names ENI {}, not the ENI given: no read of its device",
                bound.id
            ),
        ),
        None => Ok(()),
    }
}
