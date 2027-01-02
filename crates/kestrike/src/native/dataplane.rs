//! One endpoint's dataplane over its ENA port, composed in the order the
//! shared registration requires, for an owner, which runs the SPDK driver
//! in the same environment, and for a client.
//!
//! - [`allowed_devices`] lists the PCI devices the bind inventory recorded, the only
//!   ones the environment may attach.
//! - [`claim`] takes the recorded network function for a hosted start ahead of
//!   its environment: the inventory is this host's, from this boot, the
//!   function stands on `vfio-pci` and shows an ENA's PCI id, and its command
//!   register opens.
//!   [`Claimed::stop`] shows that function stopped, its bus mastering off and
//!   no request of its own pending, where the start ends with no stop of its
//!   port proven, and writes its register only where a port of the start's
//!   environment holds the function.
//!   [`Claimed::reset`] resets that function through the port that holds it
//!   and reads the reset back, which the release of a refused start owes
//!   ahead of everything it gives back: a function whose bus mastering
//!   reads off is not thereby shown to write no more.
//! - [`attach_port_in`] refuses an inventory from another instance or boot or
//!   without an ENI, then attaches the PMD's port at the recorded address,
//!   which must report the recorded MAC, and leases it from the
//!   registration. The caller maps and verifies the registration once every
//!   device attached.
//! - [`start_port`] requires the ENA's prefetchable BAR mapped write-combining
//!   by the recorded manifest's modules, as [`Host::check_wc_mapping`] checks it,
//!   then starts the port, which requires the verified registration, and
//!   returns the [`StartupReport`].
//! - [`stop_port`] proves the port's DMA off; its proof releases the packet
//!   mempools and then retires the port's lease, so the registration may
//!   undo.
//! - [`stop_allowed`] is the stop of a start that claimed no function and
//!   attached no port: it shows stopped the network function the environment
//!   was allowed, where it stands on `vfio-pci` or on no driver. It clears one
//!   the start is shown to control, resets it through the port
//!   that holds it,
//!   and reads one it is not shown to control, writing nothing; on either
//!   arm the function counts as stopped only where it then shows no request
//!   pending.
//! - [`PATCHES`] states two digests of the native patch set, as the binding
//!   crate's library holds them: the one the linked install's build record
//!   states and the one of the checkout the build read.
//!
//! Datagrams to a peer leave from [`SOURCE_PORTS`] consecutive ports at this
//! host's base port, addressed to the peer's base port through the next-hop
//! MAC the inventory recorded.

use std::cell::Cell;
use std::ffi::{CStr, CString};
use std::fmt;
use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::Arc;

use super::burst::Unproven;
use super::dma::DmaReport;
use super::ena::{EnaConfig, EnaPort, PortError, PortReading, PortReport, identified};
use super::ena_reset::{DeviceRegisters, reset_behind};
use super::env::{PciAddress, Registrations};
use super::mempool::PacketMempool;
use super::pci::{BUS_MASTER, Command};
use super::registration::{ArenaRegistration, DeviceStopped};
use super::watchdog::Supervisor;
use super::wire::Station;
use crate::bind::{ENA_PCI, EniBinding, Host, Mappings, MappingsError, VFIO, WcError, WcManifest};

/// Source ports per endpoint, from its base port.
pub const SOURCE_PORTS: u16 = crate::net::FLOWS as u16;

/// What one role records when its port starts. The port's MTU is the
/// path's within the VPC, whose ENIs carry 9001-byte frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupReport {
    pub dma: DmaReport,
    pub port: PortReport,
    pub wc: WcManifest,
    pub instance: String,
    pub eni: String,
    pub bdf: String,
    /// The host's supported-configuration arithmetic from
    /// [`envelope::check`](crate::net::envelope::check), printed on its own line after the measured values.
    /// [`start_port`] leaves it `None` for the caller to set.
    pub configuration: Option<crate::net::envelope::Arithmetic>,
}

impl StartupReport {
    pub fn short_ring(&self) -> Option<String> {
        let (granted, wanted) = (self.port.rx_ring, self.port.rx_wanted);
        (granted < wanted).then(|| {
            format!(
                "the network function {} grants a receive ring of {granted} frames where the plan asks for \
                 {wanted}: frames that arrive behind a full ring are lost, and their senders send them again",
                self.bdf
            )
        })
    }
}

impl fmt::Display for StartupReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (d, p) = (&self.dma, &self.port);
        let mac = p.mac.map(|b| format!("{b:02x}")).join(":");
        writeln!(
            f,
            "instance {} eni {} at {} mac {mac}",
            self.instance, self.eni, self.bdf
        )?;
        writeln!(
            f,
            "dma {:?} iova {:?} guest-iommu {} vfio-no-iommu {:?} pages {} of {} bytes verified {} translated {} bytes physical {} mappings {}",
            d.mode,
            d.iova_mode,
            d.guest_iommu,
            d.vfio_no_iommu,
            d.extent / d.page_size.max(1),
            d.page_size,
            d.verified_pages,
            d.translated_bytes,
            d.physical_pages,
            d.mappings
        )?;
        writeln!(
            f,
            "port {} mtu {} (max {}) rx-offloads {:#x} tx-offloads {:#x} rings rx {} tx {} segments {}",
            p.port,
            p.mtu,
            p.max_mtu,
            p.rx_offloads,
            p.tx_offloads,
            p.rx_ring,
            p.tx_ring,
            p.segments
        )?;
        writeln!(
            f,
            "data-room {} headroom {} llq entry {} push {} flr {}",
            p.data_room, p.headroom, p.llq.entry, p.llq.push, p.flr
        )?;
        write!(
            f,
            "wc kernel {} config {} patch {}",
            self.wc.kernel, self.wc.config_sha256, self.wc.patch
        )?;
        for module in &self.wc.modules {
            let file = module.file.display();
            write!(
                f,
                " {} {file} {} {}",
                module.name, module.srcversion, module.sha256
            )?;
        }
        writeln!(f)?;
        write!(f, "native {}", spdk_sys::PINS)?;
        if let Some(configuration) = &self.configuration {
            write!(f, "\n{configuration}")?;
        }
        Ok(())
    }
}

/// Two digests of the native patch set, as the binding crate's library holds
/// them: the digest the linked install's build record states, `None` where
/// the binding crate's build handed none on, ahead of the digest of the patch
/// set the build read in its checkout. Each digest is 64 lowercase
/// hexadecimal digits. The first is the record's statement and no measure of
/// the linked archives: the two differ where the record states another patch
/// set than the checkout holds, and two equal digests say that the record and
/// the checkout agree. The archives are held to the record only where the
/// starter of the build states their measure to the binding crate's build,
/// which then hands on no digest for a record that describes other archives.
/// The lab-built owner program states the two in the line its start prints;
/// its package names no binding crate, so it reads them here, and the item
/// stands under no cfg, since the two are facts of every build.
pub const PATCHES: (Option<&str>, &str) = (spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES);

/// Why the dataplane did not attach or start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataplaneError {
    /// The inventory is from another instance or boot, the host's identity is unreadable or stands under a mount, the calling thread's mount table cannot be read or fails its check, the inventory names another port, or, for a hosted start's claim, it records a storage controller beside its ENI (`role`), its ENI does not stand on `vfio-pci` (`binding`) or its function shows another device than an ENA (`device`).
    Inventory(&'static str),
    /// The inventory records no ENI.
    NoEni,
    Port(PortError),
    /// The ENA's write-combining mapping is not proven.
    Wc(WcError),
    /// A peer has no recorded next hop.
    Peer(Ipv4Addr),
}

pub(crate) fn pci_address(bdf: &str) -> Option<PciAddress> {
    let hex = |at: std::ops::Range<usize>| {
        bdf.get(at)
            .and_then(|text| u32::from_str_radix(text, 16).ok())
    };
    Some(PciAddress {
        domain: hex(0..4)?,
        bus: u8::try_from(hex(5..7)?).ok()?,
        device: u8::try_from(hex(8..10)?).ok()?,
        function: u8::try_from(hex(11..12)?).ok()?,
    })
}

/// The PCI devices the inventory recorded, each as the inventory writes its address beside the address the
/// environment is given: the volume's controller, when present, then the ENI.
fn allowed(mappings: &Mappings) -> impl Iterator<Item = (&str, PciAddress)> {
    let nvme = mappings.nvme.iter().map(|n| n.bdf.as_str());
    let eni = mappings.eni.iter().map(|e| e.eni.bdf.as_str());
    nvme.chain(eni)
        .filter_map(|bdf| Some((bdf, pci_address(bdf)?)))
}

/// The PCI devices the inventory recorded: the volume's controller, when present, then the ENI.
pub fn allowed_devices(mappings: &Mappings) -> Vec<PciAddress> {
    allowed(mappings).map(|(_, address)| address).collect()
}

pub(super) const POOLS: [&CStr; 3] = [c"kestrike-hdr", c"kestrike-pay", c"kestrike-rx"];

pub fn owner_pools(owner: u8) -> [CString; 3] {
    POOLS.map(|pool| {
        let mut name = pool.to_bytes().to_vec();
        name.extend_from_slice(format!(".{owner}").as_bytes());
        CString::new(name).expect("a pool's name and digits hold no NUL")
    })
}

/// `owners_devices` returns the controller address from `drive`, then one network function address from each
/// record of `owners`, in order.
///
/// # Errors
///
/// `owners_devices` propagates errors from `current`, `current_eni` and `marked_eni`. It returns `Inventory`
/// with `"drive"` when `drive` lacks a controller, with `"role"` when `drive` holds a network function or a
/// record of `owners` holds a controller, with `"shared"` when two records hold the same address, and with
/// `"address"` when a recorded address fails to parse.
pub fn owners_devices(
    host: &Host,
    drive: &Mappings,
    owners: &[Mappings],
) -> Result<Vec<PciAddress>, DataplaneError> {
    current(host, drive)?;
    let controller = drive.nvme.as_ref();
    let controller = controller.ok_or(DataplaneError::Inventory("drive"))?;
    if drive.eni.is_some() {
        return Err(DataplaneError::Inventory("role"));
    }
    let mut recorded = vec![controller.bdf.as_str()];
    for owner in owners {
        let function = current_eni(host, owner)?;
        if owner.nvme.is_some() {
            return Err(DataplaneError::Inventory("role"));
        }
        marked_eni(host, owner)?;
        recorded.push(function.eni.bdf.as_str());
    }
    let mut devices = Vec::with_capacity(recorded.len());
    for (at, bdf) in recorded.iter().enumerate() {
        if recorded[..at].contains(bdf) {
            return Err(DataplaneError::Inventory("shared"));
        }
        devices.push(pci_address(bdf).ok_or(DataplaneError::Inventory("address"))?);
    }
    Ok(devices)
}

/// This host's station at base port `port` and each peer's at its base
/// port, through the next-hop MAC the inventory recorded for its address.
///
/// # Errors
///
/// `NoEni`, or `Peer` naming the first peer without a recorded next hop.
pub fn stations(
    mappings: &Mappings,
    port: u16,
    peers: &[(Ipv4Addr, u16)],
) -> Result<(Station, Vec<Station>), DataplaneError> {
    let binding = mappings.eni.as_ref().ok_or(DataplaneError::NoEni)?;
    let local = Station {
        mac: binding.eni.mac,
        ip: binding.eni.ipv4.octets(),
        port,
        ports: SOURCE_PORTS,
    };
    let peers = peers
        .iter()
        .map(|&(ip, port)| {
            let (_, mac) = binding
                .next_hops
                .iter()
                .find(|(peer, _)| *peer == ip)
                .ok_or(DataplaneError::Peer(ip))?;
            Ok(Station {
                mac: *mac,
                ip: ip.octets(),
                port,
                ports: SOURCE_PORTS,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok((local, peers))
}

/// Checks that the inventory is this host's, from this boot, by the instance and boot IDs the bind module stamps a record with and the storage controller's attach compares it by: each ID is the kernel's text only where no mount covers its file, by the calling thread's mount table. A record of another boot therefore does not pass on a host where a mount shows that boot's ID.
///
/// # Errors
///
/// `Inventory` naming the host, instance or boot check: the host's where an ID cannot be read or stands under a mount, or the mount table cannot be read or fails its check.
pub(crate) fn current(host: &Host, mappings: &Mappings) -> Result<(), DataplaneError> {
    let (instance, boot) = host
        .shown_instance_and_boot()
        .ok_or(DataplaneError::Inventory("host"))?;
    mappings.check_current(&instance, &boot).map_err(|error| {
        DataplaneError::Inventory(match error {
            MappingsError::Instance => "instance",
            _ => "boot",
        })
    })
}

/// The inventory's ENI, once the inventory is this host's, from this boot.
///
/// # Errors
///
/// `Inventory` naming the host, instance or boot check, or `NoEni`.
pub(crate) fn current_eni<'m>(
    host: &Host,
    mappings: &'m Mappings,
) -> Result<&'m EniBinding, DataplaneError> {
    current(host, mappings)?;
    mappings.eni.as_ref().ok_or(DataplaneError::NoEni)
}

pub fn marked_eni(host: &Host, mappings: &Mappings) -> Result<(), DataplaneError> {
    let Some(binding) = mappings.eni.as_ref() else {
        return Ok(());
    };
    match mappings.marks.eni {
        Some(recorded) if host.instance_mark(&binding.eni.bdf) != Some(recorded) => {
            Err(DataplaneError::Inventory("function"))
        }
        _ => Ok(()),
    }
}

/// The recorded network function as a hosted start claims it ahead of its environment's native initialization: its address, the MAC the inventory records for it, and the checked access to its command register.
///
/// A claim is no control of the function. It shows that the inventory is this host's, from this boot, that the function stood on `vfio-pci` when its driver link was read and showed an ENA's PCI id, and that its `config` opened: enough to refuse a start over a record that no completed bind left, ahead of any native step, and to hold the access a later [`stop`](Self::stop) and a later [`reset`](Self::reset) need. Control is shown by a port of the start's own environment at this address, which `stop` is told and through which `reset` writes.
#[derive(Debug)]
pub(crate) struct Claimed {
    bdf: String,
    mac: [u8; 6],
    command: Command,
}

/// Claims the inventory's network function for a hosted start, with `open` as the opener of the function's command register: [`Command::open`] for the process's own stages. The inventory's freshness is read first, by [`current_eni`], then the function's driver link and its PCI id, by the bind module's own readings of them, and the register is opened last, so a stale inventory opens no function, and neither does an address that now shows another device than an ENA: the bring-up puts the recorded address on the native environment's probe list, and a refusal behind that probe cannot undo it. The claim is of the network function alone: an inventory that records a storage controller beside it is refused behind the check for a recorded interface and opens nothing. So where a start runs over the inventory it claimed with, the claim covers every function the start's environment is allowed, and the release's stop of the allowed functions, which a claiming start is not given ([`stop_allowed`]), leaves none of them with no stop. A caller that claims over the network function's record alone and starts over an inventory that records a controller leaves that controller to its caller's stage: under the claim the release makes no stop of it.
///
/// # Errors
///
/// `Inventory` naming the host, instance or boot check, or `NoEni`; `Inventory("role")` where the inventory records a storage controller; `Inventory("binding")` where the function's driver link does not read `vfio-pci`, the link a completed bind ends on, or cannot be read; `Inventory("device")` where the function's vendor and device IDs are not an ENA's, by the IDs the bind module binds, or cannot be read; and `Port` with the kind of the open's refusal, as the port's attach names a refused open of its function.
pub(crate) fn claim(
    host: &Host,
    mappings: &Mappings,
    open: impl FnOnce(&Host, &str) -> io::Result<Command>,
) -> Result<Claimed, DataplaneError> {
    let eni = &current_eni(host, mappings)?.eni;
    if mappings.nvme.is_some() {
        return Err(DataplaneError::Inventory("role"));
    }
    if host.driver_link(&eni.bdf).flatten().as_deref() != Some(VFIO) {
        return Err(DataplaneError::Inventory("binding"));
    }
    if !host
        .pci_id(&eni.bdf)
        .is_some_and(|id| ENA_PCI.contains(&id))
    {
        return Err(DataplaneError::Inventory("device"));
    }
    marked_eni(host, mappings)?;
    let command = open(host, &eni.bdf)
        .map_err(|refused| DataplaneError::Port(PortError::Pci(refused.kind())))?;
    Ok(Claimed {
        bdf: eni.bdf.clone(),
        mac: eni.mac,
        command,
    })
}

impl Claimed {
    /// The function's PCI address.
    pub(crate) fn bdf(&self) -> &str {
        &self.bdf
    }

    /// The MAC the inventory records for the function.
    pub(crate) fn mac(&self) -> [u8; 6] {
        self.mac
    }

    /// Shows the function stopped for a start that ends with no stop of its port proven, or fails: its bus mastering off and, read behind that, no request of its own pending. `held` says whether a port of the start's environment holds the function, which alone shows the start to control it.
    ///
    /// Where `held`, this clears bus mastering, reads the clear back and waits until the function has no request pending, as a port's stop does. Where not, the start is shown to control no function, and this fails with nothing read and nothing written: a function another driver or another process holds takes no write of this start's, and no reading shows the function stopped.
    ///
    /// A READING ALONE SHOWS NO STOP OF A CLAIMED FUNCTION: the start's environment was allowed the function, so its probe may have programmed it, and a device can write behind a command register that reads bus mastering off with no request pending. The rule stands here alone: each ask of a claim's stop comes through this function, the release's at its port's stop stage and the start's caller's at every other end.
    ///
    /// # Errors
    ///
    /// Where `held`, the error of [`Command::set_bus_master`]. Where not, `Other`, in words that say that no port of the start's environment holds the function.
    pub(crate) fn stop(&self, held: bool) -> io::Result<()> {
        if !held {
            let unported =
                "no port of the start's environment holds the function, so a read shows no stop";
            return Err(io::Error::other(unported));
        }
        shown_stopped(&self.command, true)
    }

    /// Resets the function through `registers`, the device registers of the port of the start's environment that shows the start to control it, and reads the reset back, as the stop of a start that claimed nothing resets a function it controls ([`Stop::Reset`]): by [`reset_behind`], over the access the claim holds to the function's command register. The caller asks it behind a [`stop`](Self::stop) that cleared the function's bus mastering, which the reset requires to read clear ahead of its write and again behind it.
    ///
    /// NO MEMORY THAT A DEVICE CAN STILL WRITE IS GIVEN BACK: a function's bus mastering that reads off does not show that the device writes no more, and its own reset, read back, does. The release of a refused start asks this ahead of everything it gives back.
    ///
    /// # Errors
    ///
    /// The error of [`reset_behind`]: a command register or a device register that does not read fit for the reset, with nothing written; a reset that the device does not show begun, or does not show ended, through the pauses of its wait, a budget taken from the reset timeout the device states; and a read-back that does not show the device ready, its queue addresses gone, its bus mastering off and no request of its own pending.
    pub(crate) fn reset(&self, registers: &impl DeviceRegisters) -> io::Result<()> {
        reset_behind(&self.command, registers)
    }
}

/// Shows the function behind `command` stopped, or fails. `held` says whether the start is shown to control the function: a hosted start's claimed function by a port of its environment that reports the recorded MAC, and [`Claimed::stop`] asks this only where one does; a function of a start that claimed none by the readings of [`stop_allowed`].
///
/// Where `held`, this clears bus mastering, reads the clear back and waits until the function has no request pending, as a port's stop does. Where not, it writes nothing: it reads the command register once and goes on only where bus mastering reads off, so that a function another driver or another process holds takes no write of this start's, and then makes the same wait, which reads the function and writes nothing. A function whose bus mastering reads off can still wait for the data of a read it issued earlier, so the read alone shows no stop.
///
/// # Errors
///
/// Where `held`, the error of [`Command::set_bus_master`]. Where not, the error of [`Command::command`], an all-zero read among them, `Other` for a register that reads bus mastering on, and the error of [`Command::no_request_pending`].
fn shown_stopped(command: &Command, held: bool) -> io::Result<()> {
    if held {
        return command.set_bus_master(false);
    }
    if command.command()? & BUS_MASTER == 0 {
        return command.no_request_pending();
    }
    let unheld = "bus mastering reads on, and the start is not shown to control the function";
    Err(io::Error::other(unheld))
}

/// Whether `reading`, a reading of the port at a function's recorded address in the start's environment, shows a port of the environment's ENA driver there, whatever its MAC: what shows a start that claimed no function to control its network function. An absent port and a failed reading show no control.
///
/// The hosted start's claim asks more, the recorded MAC as well ([`Custody`](super::bringup::Custody)), and keeps that test. This one asks the driver's name alone, by [`identified`] with the port's own MAC as the expected one: a start whose port's attach refused for the port's MAC still drives the function through that port, and its release stops it.
pub(crate) fn controls(reading: &PortReading) -> bool {
    // The port's own MAC stands as the expected one, so the landed check of a port's identity asks the driver's name alone here: a port of the ENA driver shows control whatever MAC it reports.
    matches!(reading, PortReading::Port(driver, mac) if identified(driver, *mac, *mac))
}

/// Checks the inventory against the running host, then attaches and leases the recorded ENA port. `read` takes what the attach's own reading of that port shows, where the attach made it; a refusal ahead of that reading leaves `read` as it stood.
///
/// Callers can use the environment's [`Registrations`] and probe log to attach the port from another thread.
///
/// # Errors
///
/// `Inventory`, `NoEni`, or the port's refusal.
#[expect(
    clippy::too_many_arguments,
    reason = "the attach's arguments and the two parts of the environment that a second thread borrows"
)]
pub fn attach_port_in<'e>(
    shared: &'e Registrations,
    probe: &str,
    registration: &mut ArenaRegistration<'_>,
    host: &Host,
    mappings: &Mappings,
    rx_buffers: u32,
    supervisor: Arc<dyn Supervisor>,
    read: &mut PortReading,
) -> Result<EnaPort<'e>, DataplaneError> {
    let eni = &current_eni(host, mappings)?.eni;
    let config = EnaConfig {
        mac: eni.mac,
        rx_buffers,
    };
    EnaPort::attach_in(
        shared,
        probe,
        registration,
        host,
        &eni.bdf,
        config,
        supervisor,
        read,
    )
    .map_err(DataplaneError::Port)
}

/// Proves the attached ENA's write-combining mapping, starts the port over `receive`, and reports.
///
/// # Errors
///
/// `NoEni`, `Wc` before anything starts, or the port's refusal.
pub fn start_port(
    port: &mut EnaPort<'_>,
    receive: &PacketMempool<'_>,
    registration: &ArenaRegistration<'_>,
    host: &Host,
    mappings: &Mappings,
) -> Result<StartupReport, DataplaneError> {
    let eni = &mappings.eni.as_ref().ok_or(DataplaneError::NoEni)?.eni;
    if eni.bdf != port.bdf() {
        return Err(DataplaneError::Inventory("port"));
    }
    host.check_wc_mapping(port.bdf(), &mappings.wc)
        .map_err(DataplaneError::Wc)?;
    port.start(receive, registration)
        .map_err(DataplaneError::Port)?;
    Ok(StartupReport {
        dma: registration.report(),
        port: port.report(),
        wc: mappings.wc.clone(),
        instance: mappings.instance.clone(),
        eni: eni.id.clone(),
        bdf: port.bdf().to_owned(),
        configuration: None,
    })
}

/// Proves the port's DMA off and returns the stop proof, which releases
/// the packet mempools and then retires the port's lease from the
/// registration. A port whose stop is already proven is not stopped again:
/// the call makes no access to its function and gives the proof the port
/// still holds, since a second write of the command register that failed,
/// or whose read-back failed, would lose the proven stop.
///
/// # Errors
///
/// [`Unproven`] when the stop is unproven, with the lease kept and the
/// supervisor asked to contain, or when this port's proof was already taken.
pub fn stop_port(port: &mut EnaPort<'_>) -> Result<DeviceStopped, Unproven> {
    port.stop_once()?;
    port.stop_proof().ok_or(Unproven)
}

/// The kernel drivers beside `vfio-pci` through which the pinned DPDK maps a function, so that the
/// environment's probe can have enabled a function that stands on one. The names follow that pin:
/// its PCI bus (`drivers/bus/pci/linux/pci.c`) knows a function's kernel driver by these two names
/// and `vfio-pci`.
const UIO: [&str; 2] = ["igb_uio", "uio_pci_generic"];

/// The stop of a start that claimed no function and attached no port, on `host`: shows stopped the
/// network function [`allowed_devices`] gave the environment, where it stands on `vfio-pci` or on no driver, with
/// `open` as the opener of a function's command register, [`Command::open`] for the process's own
/// stages. It needs no port's lease, so it stops a function behind a refused registration or a
/// refused attach. The release calls it for no start that claimed its network function ([`claim`]):
/// that function is shown stopped by its claim's own rule ([`Claimed::stop`]).
///
/// The stop writes a function only where the start is shown to control it, and reads it where not:
///
/// - The network function, the inventory's ENI: control is a port of the environment's ENA driver at
///   its recorded address, whatever its MAC ([`controls`]). `port` reads the port at an address in the
///   start's environment, here, at the stop.
/// - The volume's controller takes no part here: this opens it on no driver and judges none of its
///   registers. The environment's initialization opens no controller, since the library registers its
///   NVMe driver behind the bus's probe. The caller's attach opens it, and the registration counts it
///   from then until the controller's own disable read back, `CC.EN` and `CSTS.RDY` clear, or an undone
///   attach returned its lease. A count that stands holds the release at the caller's stop or ahead of
///   the undo. The bus master bit says nothing of a controller: one whose bit reads off goes on writing
///   the pages of its open reads, and the bit stays on behind its disable.
/// - With control shown it is cleared and then reset through that port,
///   and the reset read back is its proof (`reset_behind`).
/// - With no control shown it takes no write. Where no port stands at its address and the bus's log
///   shows no probe of it, it counts as stopped where its command
///   register reads bus mastering off and, read behind that, it shows no request pending, and makes the
///   stop unproven where the register reads on or cannot be read: another holder may drive it, and a
///   clear would stop that holder's device. A probed function with no port, a failed reading of the
///   port and a port of another driver make the stop unproven whatever the register reads.
/// - On either arm a function whose Transactions Pending stays set through the wait, or cannot be
///   read, makes the stop unproven ([`Command::no_request_pending`]): a read it issued earlier may
///   still be answered from memory the release gives back.
///
/// Which recorded function is opened at all turns on the bind module's judgment of its address and of
/// its `config` path, and then on its driver link, each read here, at the stop:
///
/// - With an address or a path that judgment refuses, or a link that cannot be read: no write, and the
///   stop is unproven. The judgment comes first: an address that is not canonical can name another
///   function's directory, whose link would be read as this one's.
/// - On `vfio-pci`, the driver a bind leaves it on and the probe opens it through: opened, and shown
///   stopped as its control reads.
/// - On a UIO driver ([`UIO`]), through which the probe can open and enable a function as well: no
///   open and no write, and the stop is unproven. No bind of this tree leaves a function there, so one
///   that stands there was moved from outside behind its record, and nothing here shows who drives
///   it: a clear could stop another holder's device, and a skip would report a function stopped that
///   the probe may have enabled.
/// - On no driver, with its entry standing on the bus: opened, and shown stopped as its control
///   reads. What holds of such a
///   function is that its link read absent at the stop's read, and no more. The kernel takes a
///   driver's link away ahead of that driver's remove, so a driver can still be live behind the
///   link's read; and a function that is unbound while a process still holds it open can read so,
///   with its bus mastering as the probe left it. An entry that stands with no `config` does not
///   open, and the stop is unproven.
/// - On no driver, with no entry on the bus: no write. Where `probed` answers that the start's
///   probe did not open it, it counts as stopped. That it left the bus is taken as its stop:
///   nothing here shows it for a function that kept its bus mastering behind a detach from a UIO
///   driver and was then removed in software. Where `probed` answers that the probe may have
///   opened it, the stop is unproven: the probe may have programmed it, and nothing resets it here.
/// - On any other driver: no write. Where `probed` answers that the start's probe did not open
///   it, it counts as stopped: a clear would stop the writes of a device under its own live driver.
///   Where `probed` answers that the probe may have opened it, the stop is unproven, with nothing
///   read from the function.
///
/// What the control does not show stands with that rule. A port of the start's environment is that
/// environment's hold of the function. The read of a
/// function's driver link is a snapshot: nothing holds the binding between that read and the write.
/// The stop asks nothing of the function's `reset`.
///
/// # Errors
///
/// [`String`] where a recorded function's address or `config` path is refused, its driver link
/// cannot be read or names a UIO driver, a function that the start's probe may have opened stands
/// on another driver than `vfio-pci` or has left the bus, and as [`stop_functions`] over `open` of
/// each function it opens.
pub(crate) fn stop_allowed<R: DeviceRegisters>(
    host: &Host,
    mappings: &Mappings,
    port: impl Fn(&str) -> PortReading,
    open: impl Fn(&Host, &str) -> io::Result<Command>,
    registers: impl Fn(&str) -> io::Result<R>,
    probed: impl Fn(&str) -> bool,
) -> Result<(), Unstopped> {
    let unported = Cell::new(false);
    let interface = mappings.eni.as_ref().map(|eni| eni.eni.bdf.as_str());
    let network = allowed(mappings).filter(|(bdf, _)| interface == Some(*bdf));
    let functions = network.filter_map(|(bdf, _)| {
        let refused = |why: &str| Some((bdf, Err(io::Error::other(why))));
        let unjudged = || refused("its config path or its driver link is refused");
        let Ok(config) = host.function_config(bdf) else {
            return unjudged();
        };
        match host.driver_link(bdf) {
            None => unjudged(),
            Some(Some(driver)) if UIO.contains(&driver.as_str()) => {
                refused(&format!("it stands on the driver {driver}"))
            }
            Some(Some(driver)) if driver != VFIO => match probed(bdf) {
                false => None,
                true => refused(&format!(
                    "it stands on the driver {driver}, and this start's probe may have opened it"
                )),
            },
            Some(None) if absent(&config) => match probed(bdf) {
                false => None,
                true => refused("it has left the bus, and this start's probe may have opened it"),
            },
            Some(_) => {
                let stop = match port(bdf) {
                    own if controls(&own) => registers(bdf).map(Stop::Reset),
                    PortReading::Absent if !probed(bdf) => Ok(Stop::Read),
                    shown => {
                        unported.set(shown == PortReading::Absent);
                        return refused("its probe left no port that can reset it");
                    }
                };
                let opened = open(host, bdf).and_then(|command| Ok((command, stop?)));
                Some((bdf, opened))
            }
        }
    });
    stop_functions(functions).map_err(|why| match unported.get() {
        true => Unstopped::Unported(why),
        false => Unstopped::Unproven(why),
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unstopped {
    Unproven(String),
    Unported(String),
}

/// Selects how [`stop_functions`] stops one function.
#[derive(Debug)]
pub(crate) enum Stop<R> {
    Read,
    Reset(R),
}

/// Whether the function whose `config` stands at `config`, a path the bind module judged, has left
/// the bus: its own entry, the directory that holds that attribute, is absent by the kernel's own
/// answer. An entry that stands with no `config`, and another failure to read the entry, are no
/// absence.
fn absent(config: &Path) -> bool {
    let entry = config.parent().map(Path::symlink_metadata);
    matches!(entry, Some(Err(gone)) if gone.kind() == io::ErrorKind::NotFound)
}

/// Shows each function of `functions` stopped, each with whether the start is shown to control it:
/// a function with control shown is cleared through [`Command::set_bus_master`], which
/// refuses unless the clear reads back and the function then shows no request pending, and a function
/// with none is read and not written, and passes only where its bus mastering reads off and it then
/// shows no request pending ([`Command::no_request_pending`]). Each clear is one write of the function's command register between two reads of
/// it, and the wait behind it is reads of the function's Device Status; each is a configuration
/// access, and the stop waits on no thread of this process. The wait is bounded by its reads, about a
/// second where the bit stays set, and no access has a deadline: a configuration access can wait
/// while the kernel holds the function's configuration access locked, as during a reset, and the stop
/// then waits with it. Every function is tried, also behind one that gave no proof, so one function's
/// refusal leaves no other function enabled.
///
/// # Errors
///
/// [`String`] where a function did not open, its clear failed or did not read back, with no
/// control shown its command register reads bus mastering on or cannot be read, or, on either arm,
/// its Transactions Pending stays set through the wait or cannot be read.
pub(crate) fn stop_functions<'a, R: DeviceRegisters>(
    functions: impl IntoIterator<Item = (&'a str, io::Result<(Command, Stop<R>)>)>,
) -> Result<(), String> {
    let mut unproven = Vec::new();
    for (bdf, function) in functions {
        let stopped = function.and_then(|(command, stop)| match stop {
            Stop::Read => shown_stopped(&command, false),
            Stop::Reset(registers) => {
                shown_stopped(&command, true)?;
                reset_behind(&command, &registers)
            }
        });
        if let Err(why) = stopped {
            unproven.push(format!("the function at {bdf}: {why}"));
        }
    }
    match unproven.is_empty() {
        true => Ok(()),
        false => Err(unproven.join("; ")),
    }
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StopFailure {
    Unproven,
    Late,
}

#[cfg(test)]
pub(crate) fn stop_port_watched(
    port: &mut EnaPort<'_>,
    watchdog: &super::watchdog::Watchdog,
) -> Result<DeviceStopped, StopFailure> {
    watched(stop_port(port), watchdog)
}

/// The outcome of the stop `stopped`, which the caller made just ahead of
/// this call, under `watchdog`: `Late` where the watchdog has expired by
/// now, whatever the stop returned, else the stop's own value or
/// `Unproven`. A late stop's value is dropped: a proof passed in is then
/// withheld, so the registration keeps its hold, and a stop made through
/// [`Port::stop`](super::Port::stop) leaves its proof with the port.
#[cfg(test)]
pub(crate) fn watched<T>(
    stopped: Result<T, Unproven>,
    watchdog: &super::watchdog::Watchdog,
) -> Result<T, StopFailure> {
    if watchdog.expired() {
        return Err(StopFailure::Late);
    }
    stopped.map_err(|Unproven| StopFailure::Unproven)
}
