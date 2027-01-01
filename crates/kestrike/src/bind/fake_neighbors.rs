//! The neighbor entries a scripted `ip` lists: a typed description of each
//! entry and the text `ip` prints for it, the JSON of a `neigh show` under
//! `ip -4 -json -N`.
//!
//! The JSON follows the member order of iproute2's writer from 6.2.0 to
//! 6.10.0: the address, the device, the hardware address, the flags, the
//! states and the protocol. A listing asked by a device prints no `dev`,
//! and one asked by none prints it for each entry that has a device. A
//! build of each of
//! the tags of 6.1.0 and 6.10.0 printed, for a host with no proxy entry and a device
//! with one
//! reachable entry, the listings of [`LISTED`], with the fixture's
//! addresses in the place of the host's, and a build of 6.2.0 prints them
//! byte for byte as the build of 6.1.0 does.

use std::fmt::Write as _;

use super::fake_links::quoted;

/// The command lines of the two listings of one neighbor read of the
/// device `ens6`: the proxy listing of every device, then every ordinary
/// entry of the device. The fake kernel notes the read's lookup apart.
pub(super) const READ: [&str; 2] = [
    "ip -4 -json -N neigh show proxy",
    "ip -4 -json -N neigh show dev ens6 nud all",
];

/// The file of a fixture's root that holds the proxy entries of no device,
/// one entry's object a line. The proxy entries of a device stand in the
/// file of its name under the directory `proxy`.
pub(super) const PROXIES_OF_NO_DEVICE: &str = "proxy-of-no-device";

/// What iproute2 6.1.0 and 6.10.0 print for the two listings of one
/// neighbor read: no proxy entry, and one reachable entry.
pub(super) const LISTED: [&str; 2] = [
    "[]\n",
    "[{\"dst\":\"10.0.1.1\",\"lladdr\":\"0a:00:00:00:01:01\",\"state\":[\"REACHABLE\"]}]\n",
];

/// One entry of a neighbor listing.
#[derive(Debug, Clone)]
pub(super) struct Entry {
    address: String,
    lladdr: Option<String>,
    flags: Vec<&'static str>,
    /// The state words; none for an entry in the kernel's state zero, for
    /// which `ip` prints no `state` member.
    states: Vec<&'static str>,
    protocol: Option<String>,
}

impl Entry {
    /// An entry of `address` in the kernel's state zero, with no hardware
    /// address, no flag and no protocol.
    pub(super) fn at(address: &str) -> Self {
        Self {
            address: address.to_owned(),
            lladdr: None,
            flags: Vec::new(),
            states: Vec::new(),
            protocol: None,
        }
    }

    pub(super) fn lladdr(mut self, mac: &str) -> Self {
        self.lladdr = Some(mac.to_owned());
        self
    }

    /// Adds a flag the tool prints as a member that holds `null`, as
    /// `router` and `proxy`.
    pub(super) fn flag(mut self, flag: &'static str) -> Self {
        self.flags.push(flag);
        self
    }

    /// Adds a state word.
    pub(super) fn state(mut self, state: &'static str) -> Self {
        self.states.push(state);
        self
    }

    /// Sets the protocol as the tool prints it: its number under `-N`.
    pub(super) fn protocol(mut self, protocol: &str) -> Self {
        self.protocol = Some(protocol.to_owned());
        self
    }

    /// The entry's JSON object and a newline: one line of a fixture's
    /// neighbor table, from which [`json`] makes a listing.
    pub(super) fn line(&self) -> String {
        let mut object = format!("{{\"dst\":{}", quoted(&self.address));
        if let Some(lladdr) = &self.lladdr {
            let _ = write!(object, ",\"lladdr\":{}", quoted(lladdr));
        }
        for flag in &self.flags {
            let _ = write!(object, ",{}:null", quoted(flag));
        }
        if !self.states.is_empty() {
            let states: Vec<String> = self.states.iter().map(|state| quoted(state)).collect();
            let _ = write!(object, ",\"state\":[{}]", states.join(","));
        }
        if let Some(protocol) = &self.protocol {
            let _ = write!(object, ",\"protocol\":{}", quoted(protocol));
        }
        object + "}\n"
    }
}

/// What `ip -4 -json -N neigh show` prints for `table`, the lines of a
/// fixture's neighbor table, each one entry's object: one array and a
/// newline.
pub(super) fn json(table: &str) -> String {
    let entries: Vec<&str> = table.lines().collect();
    format!("[{}]\n", entries.join(","))
}

/// What `ip -force -batch -` of iproute2 6.2.0 to 6.10.0, built with libmnl,
/// writes to its standard error for the command `number` of its input, a
/// `neigh get proxy` that the kernel answered with `ENOENT`: the kernel's
/// message, in the words it has from 5.6 to 6.18, then the command's
/// number.
pub(super) fn not_found(number: usize) -> String {
    format!("Error: Proxy neighbour entry not found.\nCommand failed -:{number}\n")
}

/// The lines of a neighbor table that holds `entries`, in order.
pub(super) fn table(entries: &[Entry]) -> String {
    entries.iter().map(Entry::line).collect()
}

/// `entry`, one line of a fixture's table, as a listing asked by no device
/// prints it for an entry of `device`: with the member `dev` behind its
/// `dst`, and a newline. The line opens with its `dst` member, as
/// [`Entry::line`] writes it.
pub(super) fn of_device(entry: &str, device: &str) -> String {
    let dst = entry.match_indices('"').nth(3).map_or(0, |(at, _)| at + 1);
    let (dst, rest) = entry.split_at(dst);
    format!("{dst},\"dev\":{}{rest}\n", quoted(device))
}
