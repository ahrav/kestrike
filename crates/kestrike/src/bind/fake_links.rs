//! The links a scripted `ip` lists: a typed description of each device and
//! the two texts `ip` prints for it, the JSON of `ip -json -details link
//! show` and the lines of `ip -4 -o link show`.
//!
//! A case describes the host's devices once, and both listings a restore
//! reads show the same host. The JSON follows the member order and the
//! string escapes of iproute2's writer from 6.1.0 to 6.10.0: `"`, `\` and
//! the five control characters it names print as escapes, and every other
//! byte as it stands.

use std::fmt::Write as _;

use super::fixture::{FakeKernel, ROUTE_READ};

/// The command line of a restore's first listing.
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
    /// The name of the device this one is stacked on, which `ip -o` prints
    /// behind `@` and the JSON as the member `link`.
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
    let devices: Vec<String> = links
        .iter()
        .map(|link| {
            let mut device = format!("{{\"ifindex\":{}", link.index);
            if let Some(lower) = &link.lower {
                let _ = write!(device, ",\"link\":{}", quoted(lower));
            }
            let _ = write!(
                device,
                ",\"ifname\":{},\"flags\":[\"BROADCAST\",\"MULTICAST\",\"UP\",\"LOWER_UP\"],\
                 \"mtu\":9001,\"qdisc\":\"mq\",\"operstate\":\"UP\",\"linkmode\":\"DEFAULT\",\
                 \"group\":{},\"txqlen\":1000,\"link_type\":{}",
                quoted(&link.name),
                quoted(&link.group),
                quoted(&link.kind),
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
            device + "}"
        })
        .collect();
    format!("[{}]\n", devices.join(","))
}

/// What `ip -4 -o link show` prints for `links`, as iproute2 6.10.0 prints a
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
/// the listing ahead of its first command and the link lines of its route
/// read.
pub(super) fn script(kernel: &FakeKernel, links: &[Link]) {
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(LINKS.to_owned(), Some(json(links)));
    outputs.insert(ROUTE_READ[2].to_owned(), Some(printed(links)));
}
