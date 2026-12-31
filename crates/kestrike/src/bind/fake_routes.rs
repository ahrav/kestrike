//! The IPv6 routes and rules a scripted `ip` lists: a typed description of
//! each route, of each next hop and of each rule, and the JSON `ip` prints
//! for them under `ip -6 -json -details -N`, in a `route show table all`
//! and in a `rule show`.
//!
//! The JSON follows the member order of iproute2's writer from 6.2.0 to
//! 6.10.0. A route prints its type, its destination, an encapsulation,
//! its gateway, its device, its table, its protocol, its scope, its
//! metric, its flags and its preference, and a multipath route its next
//! hops last; `-details` prints the type, the table, the protocol and the
//! scope whatever they hold, and `-N` each as its number in a string. A
//! rule prints its priority, `not`, its source, its destination, the
//! devices it selects by, each with the mark of a detached device behind
//! its name where the kernel gives one, its table and its protocol. A build of each of
//! the tags of 6.2.0, 6.3.0 and 6.10.0 printed, for a host with one
//! device that holds a link-local address, the two listings of
//! [`LISTED`], with the fixture's names and address in the place of the
//! host's. Those listings hold the kernel's own entries and the two
//! rules a host starts with. The place of a gateway, an encapsulation
//! and next hops in a route, and of `not` and a selector in a rule,
//! follows the tool's source and no listing a build printed.

use std::fmt::Write as _;

use super::fake_links::quoted;

/// The command lines of a capture's IPv6 program on a host with IPv6: the
/// host's links, every IPv6 route of the host and the host's IPv6 rules.
pub(super) const READ6: [&str; 3] = [
    "ip -6 -json -details -N link show",
    "ip -6 -json -details -N route show table all",
    "ip -6 -json -details -N rule show",
];

/// What iproute2 6.2.0, 6.3.0 and 6.10.0 print for the route listing and
/// the rule listing of [`READ6`] on a host whose one device `ens6` holds
/// the link-local address `fe80::811:22ff:fe33:4455`: the kernel's own
/// entries of the device and of the loopback device, and the two rules a
/// host holds until one is added.
pub(super) const LISTED: [&str; 2] = [
    "[{\"type\":\"1\",\"dst\":\"fe80::/64\",\"dev\":\"ens6\",\"table\":\"254\",\"protocol\":\"2\",\"scope\":\"0\",\"metric\":256,\"flags\":[],\"pref\":\"medium\"},\
     {\"type\":\"2\",\"dst\":\"::1\",\"dev\":\"lo\",\"table\":\"255\",\"protocol\":\"2\",\"scope\":\"0\",\"metric\":0,\"flags\":[],\"pref\":\"medium\"},\
     {\"type\":\"2\",\"dst\":\"fe80::811:22ff:fe33:4455\",\"dev\":\"ens6\",\"table\":\"255\",\"protocol\":\"2\",\"scope\":\"0\",\"metric\":0,\"flags\":[],\"pref\":\"medium\"},\
     {\"type\":\"5\",\"dst\":\"ff00::/8\",\"dev\":\"ens6\",\"table\":\"255\",\"protocol\":\"2\",\"scope\":\"0\",\"metric\":256,\"flags\":[],\"pref\":\"medium\"}]\n",
    "[{\"priority\":0,\"src\":\"all\",\"table\":\"255\",\"protocol\":\"2\"},{\"priority\":32766,\"src\":\"all\",\"table\":\"254\",\"protocol\":\"2\"}]\n",
];

/// One next hop of a multipath route, an object of the member `nexthops`.
#[derive(Debug, Clone)]
pub(super) struct Hop {
    /// JSON members printed as they stand ahead of the gateway, each closed
    /// by a comma, for an encapsulation: `"encap":{"encap_type":"mpls"},`.
    ahead: String,
    gateway: Option<String>,
    dev: String,
}

impl Hop {
    /// A next hop on the device `dev` with no gateway.
    pub(super) fn on(dev: &str) -> Self {
        Self {
            ahead: String::new(),
            gateway: None,
            dev: dev.to_owned(),
        }
    }

    pub(super) fn via(mut self, gateway: &str) -> Self {
        self.gateway = Some(gateway.to_owned());
        self
    }

    /// Adds JSON members ahead of the gateway, each closed by a comma.
    pub(super) fn ahead(mut self, members: &str) -> Self {
        self.ahead.push_str(members);
        self
    }

    fn object(&self) -> String {
        let mut hop = format!("{{{}", self.ahead);
        if let Some(gateway) = &self.gateway {
            let _ = write!(hop, "\"gateway\":{},", quoted(gateway));
        }
        let _ = write!(
            hop,
            "\"dev\":{},\"weight\":1,\"flags\":[]}}",
            quoted(&self.dev)
        );
        hop
    }
}

/// One route of an IPv6 route listing.
#[derive(Debug, Clone)]
pub(super) struct Route {
    /// The number of the route's type: 1 unicast, 2 local, 4 anycast, 5
    /// multicast.
    kind: u32,
    dst: String,
    /// JSON members printed as they stand behind the destination, each
    /// led by a comma, for a member the typed fields do not hold:
    /// `,"nhid":6`, `,"encap":{"encap_type":"mpls","dst":"100"}`.
    ahead: String,
    gateway: Option<String>,
    dev: Option<String>,
    table: u32,
    protocol: u32,
    metric: u32,
    flags: Vec<&'static str>,
    /// JSON members printed as they stand behind the flags, each led by a
    /// comma: `,"expires":1700`.
    behind: String,
    hops: Vec<Hop>,
}

impl Route {
    /// A unicast route to `dst` in the main table as `ip -6 route add`
    /// writes one with no further word: the protocol `boot`, the global
    /// scope, the metric 1024 and the preference `medium`, with no device.
    pub(super) fn to(dst: &str) -> Self {
        Self {
            kind: 1,
            dst: dst.to_owned(),
            ahead: String::new(),
            gateway: None,
            dev: None,
            table: 254,
            protocol: 3,
            metric: 1024,
            flags: Vec::new(),
            behind: String::new(),
            hops: Vec::new(),
        }
    }

    /// The route of the main table the kernel keeps for a device `dev`
    /// that holds a link-local address.
    pub(super) fn link_local(dev: &str) -> Self {
        Self::to("fe80::/64").dev(dev).protocol(2).metric(256)
    }

    /// The local table's entry of the address `address` of the device
    /// `dev`.
    pub(super) fn local(address: &str, dev: &str) -> Self {
        (Self::to(address).kind(2).dev(dev).table(255))
            .protocol(2)
            .metric(0)
    }

    /// The local table's multicast entry of the device `dev`.
    pub(super) fn multicast(dev: &str) -> Self {
        (Self::to("ff00::/8").kind(5).dev(dev).table(255))
            .protocol(2)
            .metric(256)
    }

    pub(super) fn kind(mut self, kind: u32) -> Self {
        self.kind = kind;
        self
    }

    pub(super) fn via(mut self, gateway: &str) -> Self {
        self.gateway = Some(gateway.to_owned());
        self
    }

    pub(super) fn dev(mut self, dev: &str) -> Self {
        self.dev = Some(dev.to_owned());
        self
    }

    pub(super) fn table(mut self, table: u32) -> Self {
        self.table = table;
        self
    }

    pub(super) fn protocol(mut self, protocol: u32) -> Self {
        self.protocol = protocol;
        self
    }

    pub(super) fn metric(mut self, metric: u32) -> Self {
        self.metric = metric;
        self
    }

    /// Adds a word of the member `flags`, as `linkdown` and `dead`.
    pub(super) fn flag(mut self, flag: &'static str) -> Self {
        self.flags.push(flag);
        self
    }

    /// Adds JSON members behind the destination, each led by a comma.
    pub(super) fn ahead(mut self, members: &str) -> Self {
        self.ahead.push_str(members);
        self
    }

    /// Adds JSON members behind the flags, each led by a comma.
    pub(super) fn behind(mut self, members: &str) -> Self {
        self.behind.push_str(members);
        self
    }

    /// Adds a next hop; a route with one prints the member `nexthops`.
    pub(super) fn hop(mut self, hop: Hop) -> Self {
        self.hops.push(hop);
        self
    }

    /// The name of each device the route names: its own and each next
    /// hop's.
    pub(super) fn devices(&self) -> impl Iterator<Item = &str> {
        let hops = self.hops.iter().map(|hop| hop.dev.as_str());
        self.dev.as_deref().into_iter().chain(hops)
    }

    fn object(&self) -> String {
        let mut route = format!(
            "{{\"type\":\"{}\",\"dst\":{}{}",
            self.kind,
            quoted(&self.dst),
            self.ahead
        );
        if let Some(gateway) = &self.gateway {
            let _ = write!(route, ",\"gateway\":{}", quoted(gateway));
        }
        if let Some(dev) = &self.dev {
            let _ = write!(route, ",\"dev\":{}", quoted(dev));
        }
        let flags: Vec<String> = self.flags.iter().map(|flag| quoted(flag)).collect();
        let _ = write!(
            route,
            ",\"table\":\"{}\",\"protocol\":\"{}\",\"scope\":\"0\",\"metric\":{},\"flags\":[{}]{},\
             \"pref\":\"medium\"",
            self.table,
            self.protocol,
            self.metric,
            flags.join(","),
            self.behind,
        );
        if !self.hops.is_empty() {
            let hops: Vec<String> = self.hops.iter().map(Hop::object).collect();
            let _ = write!(route, ",\"nexthops\":[{}]", hops.join(","));
        }
        route + "}"
    }
}

/// What `ip -6 -json -details -N route show table all` prints for
/// `routes`: one array and a newline.
pub(super) fn json(routes: &[Route]) -> String {
    let routes: Vec<String> = routes.iter().map(Route::object).collect();
    format!("[{}]\n", routes.join(","))
}

/// One rule of a JSON rule listing, of either family: the tool's writer
/// prints an IPv4 rule and an IPv6 rule by the same members.
#[derive(Debug, Clone)]
pub(super) struct Rule {
    priority: u32,
    not: bool,
    /// The source and the destination, each an address and the prefix
    /// length the tool prints where it is not the family's whole length.
    src: Option<(String, Option<u32>)>,
    dst: Option<(String, Option<u32>)>,
    iif: Option<String>,
    oif: Option<String>,
    /// Whether the kernel marks each device the rule selects by as
    /// detached, which the tool prints as the member `iif_detached` or
    /// `oif_detached` behind the device's name: no device holds the name.
    /// The member's value as it prints: `null`, as the tool prints it, or
    /// the value a case gives it.
    detached: Option<&'static str>,
    /// Whether the name the rule selects by left its device: the rule
    /// stays attached to that device's index, and no link holds the name.
    left: bool,
    table: u32,
    /// The protocol's number: 2 for a rule the kernel wrote. A rule the
    /// fixture adds carries 3, as one added under `protocol boot`; the
    /// kernel gives a rule added with no such word the protocol 0. No
    /// reader reads the member.
    protocol: u32,
}

impl Rule {
    /// A rule at `priority` from every source that looks the table
    /// `table` up, as a caller adds it under `protocol boot`.
    pub(super) fn lookup(priority: u32, table: u32) -> Self {
        Self {
            priority,
            not: false,
            src: None,
            dst: None,
            iif: None,
            oif: None,
            detached: None,
            left: false,
            table,
            protocol: 3,
        }
    }

    pub(super) fn not(mut self) -> Self {
        self.not = true;
        self
    }

    /// Sets the source: an address, with its prefix length where that is
    /// not the family's whole length.
    pub(super) fn from(mut self, address: &str, length: Option<u32>) -> Self {
        self.src = Some((address.to_owned(), length));
        self
    }

    /// Sets the destination, as [`from`](Self::from) sets the source.
    pub(super) fn to(mut self, address: &str, length: Option<u32>) -> Self {
        self.dst = Some((address.to_owned(), length));
        self
    }

    pub(super) fn iif(mut self, name: &str) -> Self {
        self.iif = Some(name.to_owned());
        self
    }

    pub(super) fn oif(mut self, name: &str) -> Self {
        self.oif = Some(name.to_owned());
        self
    }

    /// Marks each device the rule selects by as detached.
    pub(super) fn detached(self) -> Self {
        self.marked("null")
    }

    /// Gives each device the rule selects by the mark of a detached device
    /// with `value`, a JSON value as it prints, in the mark's place.
    pub(super) fn marked(mut self, value: &'static str) -> Self {
        self.detached = Some(value);
        self
    }

    /// Takes the name the rule selects by off its device: the rule prints
    /// as attached, and [`devices`](Self::devices) gives no link for it.
    pub(super) fn left(mut self) -> Self {
        self.left = true;
        self
    }

    /// The name of each device the rule selects by that a link of the host
    /// holds: none for a rule that is detached or whose name left.
    pub(super) fn devices(&self) -> impl Iterator<Item = &str> {
        let held = !(self.detached.is_some() || self.left);
        let names = [self.iif.as_deref(), self.oif.as_deref()];
        names.into_iter().flatten().filter(move |_| held)
    }

    pub(super) fn protocol(mut self, protocol: u32) -> Self {
        self.protocol = protocol;
        self
    }

    fn object(&self) -> String {
        let mut rule = format!("{{\"priority\":{}", self.priority);
        if self.not {
            rule.push_str(",\"not\":null");
        }
        let prefix = |rule: &mut String, name: &str, prefix: &(String, Option<u32>)| {
            let _ = write!(rule, ",\"{name}\":{}", quoted(&prefix.0));
            if let Some(length) = prefix.1 {
                let _ = write!(rule, ",\"{name}len\":{length}");
            }
        };
        match &self.src {
            Some(src) => prefix(&mut rule, "src", src),
            None => rule.push_str(",\"src\":\"all\""),
        }
        if let Some(dst) = &self.dst {
            prefix(&mut rule, "dst", dst);
        }
        if let Some(iif) = &self.iif {
            let _ = write!(rule, ",\"iif\":{}", quoted(iif));
            if let Some(mark) = self.detached {
                let _ = write!(rule, ",\"iif_detached\":{mark}");
            }
        }
        if let Some(oif) = &self.oif {
            let _ = write!(rule, ",\"oif\":{}", quoted(oif));
            if let Some(mark) = self.detached {
                let _ = write!(rule, ",\"oif_detached\":{mark}");
            }
        }
        let _ = write!(
            rule,
            ",\"table\":\"{}\",\"protocol\":\"{}\"}}",
            self.table, self.protocol
        );
        rule
    }
}

/// The two IPv6 rules a host holds until one is added: the local table
/// at priority 0 and the main table at 32766, each the kernel's.
pub(super) fn host_rules() -> Vec<Rule> {
    vec![
        Rule::lookup(0, 255).protocol(2),
        Rule::lookup(32766, 254).protocol(2),
    ]
}

/// What `ip -json -details -N rule show` prints for `rules` under `-6`
/// or `-4`: one array and a newline.
pub(super) fn rules_json(rules: &[Rule]) -> String {
    let rules: Vec<String> = rules.iter().map(Rule::object).collect();
    format!("[{}]\n", rules.join(","))
}

/// The command lines of a capture's program of the links and the IPv4
/// rules, on a host with IPv6 and on one without: the host's links and
/// the host's IPv4 rules.
pub(super) const READ4: [&str; 2] = [
    "ip -4 -json -details -N link show",
    "ip -4 -json -details -N rule show",
];

/// The command line of a capture's printed listing of the IPv4 rules. The
/// text a case scripts for it is the host's table of IPv4 rules.
pub(super) const RULES4_PRINTED: &str = "ip -4 -o rule show";
