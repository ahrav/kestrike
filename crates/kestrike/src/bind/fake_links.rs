//! The links and addresses a scripted `ip` lists: a typed description of
//! each device and of each address, and the JSON `ip` prints for them, in
//! a link listing (`ip -json link show`) and in the address
//! listing of one device (`ip -json -details -N addr show dev <name>`).
//!
//! A case describes the host's devices once, and both link listings a
//! restore reads show the same host; a capture's case describes the ENI's
//! link and its addresses once. The JSON follows the string escapes of
//! iproute2's writer from 6.2.0 to 6.10.0: `"`, `\` and the five control
//! characters it names print as escapes, and every other byte as it
//! stands. It follows the writer's member order for the members a link
//! or an address holds as fields. The members a case gives raw, through
//! the two `members` fields, are written as given at one fixed place,
//! which can be another place than the tool prints them at.

use std::fmt::Write as _;

use super::fixture::{ENI_MAC, FakeKernel};

/// The command line of each of a restore's two link listings.
pub(super) const LINKS: &str = "ip -json link show";
/// The command line of the listing a bind and a release read the tool's
/// version from.
pub(super) const VERSION: &str = "ip -V";
/// What `ip -V` prints on the fixture host, as iproute2 6.10.0 built with
/// libbpf prints it.
pub(super) const VERSION_LINE: &str = "ip utility, iproute2-6.10.0, libbpf 1.6.1\n";

/// One device of a link listing.
#[derive(Debug, Clone)]
pub(super) struct Link {
    pub(super) index: u32,
    pub(super) name: String,
    /// The link type as `ip` names it, `ether` for an Ethernet device.
    pub(super) kind: String,
    /// The hardware address, `None` for a device that has none, as a TUN
    /// device.
    pub(super) address: Option<String>,
    /// The name of the device's group.
    pub(super) group: String,
    pub(super) altnames: Vec<String>,
    pub(super) alias: Option<String>,
    /// The name of the device this one is stacked on, which the JSON
    /// prints as the member `link`.
    pub(super) lower: Option<String>,
    /// JSON members printed as they stand behind `max_mtu`, or behind the
    /// device's address in a listing without `-details`, each led by a
    /// comma, for a member the binder does not read: `,"link_netnsid":-1`.
    pub(super) members: String,
}

impl Link {
    /// An Ethernet device named `name` at `index` with the hardware address
    /// `mac`, no alternative name and no alias.
    pub(super) fn ether(index: u32, name: &str, mac: &str) -> Self {
        Self {
            index,
            name: name.to_owned(),
            kind: "ether".to_owned(),
            address: Some(mac.to_owned()),
            group: "default".to_owned(),
            altnames: Vec::new(),
            alias: None,
            lower: None,
            members: String::new(),
        }
    }

    pub(super) fn altname(mut self, name: &str) -> Self {
        self.altnames.push(name.to_owned());
        self
    }

    pub(super) fn alias(mut self, alias: &str) -> Self {
        self.alias = Some(alias.to_owned());
        self
    }

    pub(super) fn on(mut self, lower: &str) -> Self {
        self.lower = Some(lower.to_owned());
        self
    }

    pub(super) fn with(mut self, members: &str) -> Self {
        self.members.push_str(members);
        self
    }
}

/// The lifetime `ip` prints for an address that never expires.
pub(super) const FOREVER: u32 = u32::MAX;

/// One address of a device, an object of the member `addr_info` in the
/// device's address listing.
#[derive(Debug, Clone)]
pub(super) struct Address {
    /// `inet` or `inet6`.
    pub(super) family: String,
    pub(super) local: Option<String>,
    /// `ip` prints a peer's address as the member `address`.
    pub(super) peer: Option<String>,
    pub(super) prefix: u32,
    pub(super) metric: Option<u32>,
    pub(super) broadcast: Option<String>,
    /// `-N` prints the scope as its number: `0` global, `253` link, `254` host.
    pub(super) scope: String,
    /// `ip` writes each flag name as a JSON member with value `true`.
    pub(super) flags: Vec<String>,
    /// `-N` prints the protocol number.
    pub(super) protocol: Option<String>,
    pub(super) label: Option<String>,
    /// The valid and the preferred lifetime in seconds.
    pub(super) lifetimes: (u32, u32),
    /// The writer appends `members` verbatim after the lifetimes. Each member
    /// includes its leading comma, as in `,"anycast":"10.0.1.0"`.
    pub(super) members: String,
}

impl Address {
    /// `inet` creates a global IPv4 address labeled `label` with empty
    /// `flags` and sets both lifetimes to [`FOREVER`].
    pub(super) fn inet(local: &str, prefix: u32, label: &str) -> Self {
        Self {
            family: "inet".to_owned(),
            local: Some(local.to_owned()),
            peer: None,
            prefix,
            metric: None,
            broadcast: None,
            scope: "0".to_owned(),
            flags: Vec::new(),
            protocol: None,
            label: Some(label.to_owned()),
            lifetimes: (FOREVER, FOREVER),
            members: String::new(),
        }
    }

    pub(super) fn family(mut self, family: &str) -> Self {
        self.family = family.to_owned();
        self
    }

    pub(super) fn unaddressed(mut self) -> Self {
        self.local = None;
        self
    }

    pub(super) fn peer(mut self, peer: &str) -> Self {
        self.peer = Some(peer.to_owned());
        self
    }

    pub(super) fn metric(mut self, metric: u32) -> Self {
        self.metric = Some(metric);
        self
    }

    pub(super) fn broadcast(mut self, broadcast: &str) -> Self {
        self.broadcast = Some(broadcast.to_owned());
        self
    }

    pub(super) fn scope(mut self, scope: &str) -> Self {
        self.scope = scope.to_owned();
        self
    }

    pub(super) fn flag(mut self, flag: &str) -> Self {
        self.flags.push(flag.to_owned());
        self
    }

    pub(super) fn protocol(mut self, protocol: &str) -> Self {
        self.protocol = Some(protocol.to_owned());
        self
    }

    pub(super) fn label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }

    pub(super) fn unlabeled(mut self) -> Self {
        self.label = None;
        self
    }

    pub(super) fn lifetimes(mut self, valid: u32, preferred: u32) -> Self {
        self.lifetimes = (valid, preferred);
        self
    }

    pub(super) fn with(mut self, members: &str) -> Self {
        self.members.push_str(members);
        self
    }

    fn object(&self) -> String {
        let mut address = format!("{{\"family\":{}", quoted(&self.family));
        // The tool prints the peer, the prefix length and the metric where
        // the address holds a local address.
        if let Some(local) = &self.local {
            let _ = write!(address, ",\"local\":{}", quoted(local));
            if let Some(peer) = &self.peer {
                let _ = write!(address, ",\"address\":{}", quoted(peer));
            }
            let _ = write!(address, ",\"prefixlen\":{}", self.prefix);
            if let Some(metric) = self.metric {
                let _ = write!(address, ",\"metric\":{metric}");
            }
        }
        if let Some(broadcast) = &self.broadcast {
            let _ = write!(address, ",\"broadcast\":{}", quoted(broadcast));
        }
        let _ = write!(address, ",\"scope\":{}", quoted(&self.scope));
        for flag in &self.flags {
            let _ = write!(address, ",{}:true", quoted(flag));
        }
        if let Some(protocol) = &self.protocol {
            let _ = write!(address, ",\"protocol\":{}", quoted(protocol));
        }
        if let Some(label) = &self.label {
            let _ = write!(address, ",\"label\":{}", quoted(label));
        }
        let (valid, preferred) = self.lifetimes;
        let _ = write!(
            address,
            ",\"valid_life_time\":{valid},\"preferred_life_time\":{preferred}{}}}",
            self.members,
        );
        address
    }
}

/// The fixture's ENI as a capture's listing shows it: `ens6` at the
/// interface index 6, the index the fixture's kernel holds for it, with
/// no alternative name and no alias.
pub(super) fn ens6() -> Link {
    Link::ether(6, "ens6", ENI_MAC)
}

/// The one address of the fixture's ENI: 10.0.1.5/24 at metric 1003 with
/// its broadcast address, global and dynamic, both lifetimes 3000 seconds.
pub(super) fn ens6_address() -> Address {
    Address::inet("10.0.1.5", 24, "ens6")
        .metric(1003)
        .broadcast("10.0.1.255")
        .flag("dynamic")
        .lifetimes(3000, 3000)
}

/// The command line of a capture's address listing of the device `name`.
pub(super) fn address_listing(name: &str) -> String {
    format!("ip -json -details -N addr show dev {name}")
}

/// What the address listing of `link` prints where the device holds
/// `addresses`: one array and a newline, the device's link object as `-N`
/// prints it with the member `addr_info` behind its other members.
pub(super) fn addressed(link: &Link, addresses: &[Address]) -> String {
    format!("[{}]\n", object(link, true, Some(addresses)))
}

/// Scripts `kernel` to show `link` with `addresses` in a capture's address
/// listing of that device, and in the link listing of its program of the
/// links and the IPv4 rules, which shows the device as the address
/// listing does until a case scripts that listing itself.
pub(super) fn script_addresses(kernel: &FakeKernel, link: &Link, addresses: &[Address]) {
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(
        address_listing(&link.name),
        Some(addressed(link, addresses)),
    );
    let mut shown = kernel.addressed.borrow_mut();
    shown.insert(link.name.clone(), link.clone());
}

/// `text` as iproute2's JSON writer prints a string.
pub(super) fn quoted(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '\t' => quoted.push_str("\\t"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\u{c}' => quoted.push_str("\\f"),
            '\u{8}' => quoted.push_str("\\b"),
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            other => quoted.push(other),
        }
    }
    quoted + "\""
}

/// What `ip -json link show` prints for `links`: one array and a
/// newline, each device an object whose typed members stand in the tool's
/// order, with the members a case gave raw at their fixed place. The
/// members the tool prints under `-details` alone are left out.
pub(super) fn json(links: &[Link]) -> String {
    let devices: Vec<String> = (links.iter())
        .map(|link| object(link, false, None))
        .collect();
    format!("[{}]\n", devices.join(","))
}

/// What `ip -json -details -N link show` prints for `links`, as [`json`]
/// does without the two flags: a device's group and its link type print
/// as their numbers, and the members of `-details` stand in it.
pub(super) fn json_numeric(links: &[Link]) -> String {
    let devices: Vec<String> = (links.iter())
        .map(|link| object(link, true, None))
        .collect();
    format!("[{}]\n", devices.join(","))
}

fn object(link: &Link, numeric: bool, addresses: Option<&[Address]>) -> String {
    let mut device = format!("{{\"ifindex\":{}", link.index);
    if let Some(lower) = &link.lower {
        let _ = write!(device, ",\"link\":{}", quoted(lower));
    }
    let _ = write!(
        device,
        ",\"ifname\":{},\"flags\":[\"BROADCAST\",\"MULTICAST\",\"UP\",\"LOWER_UP\"],\
         \"mtu\":9001,\"qdisc\":\"mq\",\"operstate\":\"UP\"",
        quoted(&link.name),
    );
    if addresses.is_none() {
        device.push_str(",\"linkmode\":\"DEFAULT\"");
    }
    let group = match (numeric, link.group.as_str()) {
        (true, "default") => "0",
        (_, group) => group,
    };
    let kind = match (numeric, link.kind.as_str()) {
        (true, "ether") => "[1]",
        (_, kind) => kind,
    };
    let _ = write!(
        device,
        ",\"group\":{},\"txqlen\":1000,\"link_type\":{}",
        quoted(group),
        quoted(kind),
    );
    if let Some(address) = &link.address {
        let _ = write!(
            device,
            ",\"address\":{},\"broadcast\":\"ff:ff:ff:ff:ff:ff\"",
            quoted(address)
        );
    }
    // The listings under `-N` are the two a capture reads, each under `-details` as well.
    if numeric {
        device.push_str(",\"promiscuity\":0,\"allmulti\":0,\"min_mtu\":128,\"max_mtu\":9216");
    }
    device.push_str(&link.members);
    if numeric {
        device.push_str(
            ",\"num_tx_queues\":2,\"num_rx_queues\":2,\"gso_max_size\":65536,\
             \"gso_max_segs\":65535,\"tso_max_size\":65536,\"tso_max_segs\":65535,\
             \"gro_max_size\":65536",
        );
    }
    if let Some(alias) = &link.alias {
        let _ = write!(device, ",\"ifalias\":{}", quoted(alias));
    }
    if !link.altnames.is_empty() {
        let names: Vec<String> = link.altnames.iter().map(|name| quoted(name)).collect();
        let _ = write!(device, ",\"altnames\":[{}]", names.join(","));
    }
    if let Some(addresses) = addresses {
        let printed: Vec<String> = addresses.iter().map(Address::object).collect();
        let _ = write!(device, ",\"addr_info\":[{}]", printed.join(","));
    }
    device + "}"
}

/// Scripts `kernel` to list `links` in each link listing a restore reads:
/// the listing ahead of its first command and the one of its route read.
pub(super) fn script(kernel: &FakeKernel, links: &[Link]) {
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(LINKS.to_owned(), Some(json(links)));
}
