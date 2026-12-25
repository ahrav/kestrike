//! The links and addresses a scripted `ip` lists: a typed description of
//! each device and of each address, and the texts `ip` prints for them,
//! the JSON of a link listing and of an address listing and the line of
//! `ip -o link show` for a device.
//!
//! A case describes the host's devices once, and both link listings a
//! restore reads show the same host. The JSON follows the member order and the
//! string escapes of iproute2's writer from 6.1.0 to 6.10.0: `"`, `\` and
//! the five control characters it names print as escapes, and every other
//! byte as it stands.

use std::fmt::Write as _;

use super::fixture::{ENI_MAC, FakeKernel};

/// The command line of each of a restore's two link listings.
pub(super) const LINKS: &str = "ip -json -details link show";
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
    /// JSON members printed as they stand behind `max_mtu`, each led by a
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

/// `ip` prints this lifetime for an address that never expires.
pub(super) const FOREVER: u32 = u32::MAX;

/// `ip -json -details -N addr show` emits one object per address in
/// `addr_info`.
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

    pub(super) fn metric(mut self, metric: u32) -> Self {
        self.metric = Some(metric);
        self
    }

    pub(super) fn broadcast(mut self, broadcast: &str) -> Self {
        self.broadcast = Some(broadcast.to_owned());
        self
    }

    pub(super) fn flag(mut self, flag: &str) -> Self {
        self.flags.push(flag.to_owned());
        self
    }

    pub(super) fn lifetimes(mut self, valid: u32, preferred: u32) -> Self {
        self.lifetimes = (valid, preferred);
        self
    }

    fn object(&self) -> String {
        let mut address = format!("{{\"family\":{}", quoted(&self.family));
        if let Some(local) = &self.local {
            let _ = write!(address, ",\"local\":{}", quoted(local));
        }
        if let Some(peer) = &self.peer {
            let _ = write!(address, ",\"address\":{}", quoted(peer));
        }
        let _ = write!(address, ",\"prefixlen\":{}", self.prefix);
        if let Some(metric) = self.metric {
            let _ = write!(address, ",\"metric\":{metric}");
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

pub(super) fn ens6() -> Link {
    Link::ether(3, "ens6", ENI_MAC)
}

pub(super) fn ens6_address() -> Address {
    Address::inet("10.0.1.5", 24, "ens6")
        .metric(1003)
        .broadcast("10.0.1.255")
        .flag("dynamic")
        .lifetimes(3000, 3000)
}

pub(super) fn address_listing(name: &str) -> String {
    format!("ip -json -details -N addr show dev {name}")
}

pub(super) fn addressed(link: &Link, addresses: &[Address]) -> String {
    format!("[{}]\n", object(link, Some(addresses)))
}

pub(super) fn script_addresses(kernel: &FakeKernel, link: &Link, addresses: &[Address]) {
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(
        address_listing(&link.name),
        Some(addressed(link, addresses)),
    );
    outputs.insert(
        format!("ip -6 -o link show dev {}", link.name),
        Some(printed(std::slice::from_ref(link))),
    );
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

/// What `ip -json -details link show` prints for `links`: one array and a
/// newline, each device an object whose members stand in the tool's order.
pub(super) fn json(links: &[Link]) -> String {
    let devices: Vec<String> = links.iter().map(|link| object(link, None)).collect();
    format!("[{}]\n", devices.join(","))
}

fn object(link: &Link, addresses: Option<&[Address]>) -> String {
    let numeric = addresses.is_some();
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
    if !numeric {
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
    let _ = write!(
        device,
        ",\"promiscuity\":0,\"allmulti\":0,\"min_mtu\":128,\"max_mtu\":9216{},\
         \"num_tx_queues\":2,\"num_rx_queues\":2,\"gso_max_size\":65536,\
         \"gso_max_segs\":65535,\"tso_max_size\":65536,\"tso_max_segs\":65535,\
         \"gro_max_size\":65536",
        link.members,
    );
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

/// What `ip -o link show` prints for `links`, as iproute2 6.10.0 prints a
/// device: one line each, the alias and each alternative name behind a
/// backslash, and an alias as it stands, with its newlines.
pub(super) fn printed(links: &[Link]) -> String {
    let mut listing = String::new();
    for link in links {
        let lower = link.lower.as_ref().map(|lower| format!("@{lower}"));
        let address =
            (link.address.as_ref()).map(|address| format!("{address} brd ff:ff:ff:ff:ff:ff"));
        let _ = write!(
            listing,
            "{}: {}{}: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 9001 qdisc mq state UP mode DEFAULT group \
             {} qlen 1000\\    link/{} {}",
            link.index,
            link.name,
            lower.unwrap_or_default(),
            link.group,
            link.kind,
            address.unwrap_or_default(),
        );
        if let Some(alias) = &link.alias {
            let _ = write!(listing, "\\    alias {alias}");
        }
        for name in &link.altnames {
            let _ = write!(listing, "\\    altname {name}");
        }
        listing.push('\n');
    }
    listing
}

/// Scripts `kernel` to list `links` in each link listing a restore reads:
/// the listing ahead of its first command and the one of its route read.
pub(super) fn script(kernel: &FakeKernel, links: &[Link]) {
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(LINKS.to_owned(), Some(json(links)));
}
