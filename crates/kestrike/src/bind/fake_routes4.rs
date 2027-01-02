//! The IPv4 routes a scripted `ip` lists for a capture, from the printed
//! route listings a case scripted: the tool's JSON of them
//! (`ip -4 -json -details -N route show table all`) and, for a route of a
//! device that holds metrics, its message of the route dump
//! (`ip -4 route save table all`).
//!
//! The kernel holds one table of routes and the tool prints it in several
//! forms. A case scripts the printed lines of `ip -4 -o`, which a release
//! reads, as the listing by a device and as the complete listing, and
//! [`list`] gives the fixture's kernel the other forms of the same
//! routes: each route of a listing by device under that device, and each
//! route of the complete listing that is no copy of one of those.
//!
//! The JSON follows `print_route` of iproute2, which is the same text at
//! 6.2.0 and 6.10.0: the type, the destination, `nhid`, the type of
//! service, the gateway, the device, the table, the protocol, the scope,
//! the preferred source, the metric, the flags, the realms, the expiry,
//! the metrics and, last, the next hops. `-details` prints the type, the
//! table, the protocol and the scope whatever they hold, and `-N` each as
//! its number in a string, the type of service as `0x` and two
//! hexadecimal digits. A build of 6.10.0 printed the routes of
//! [`LISTED`] for a host with one device, with the fixture's names and
//! addresses in the place of the host's. The place of every other member
//! follows the tool's source and no listing a build printed.
//!
//! The dump follows the kernel's layout of a route message
//! (`linux/rtnetlink.h`): the header, the route's own fields, and its
//! attributes, the metrics among them with the lock mask.

use std::fmt::Write as _;

use super::fake_links::{self, quoted};
use super::fake_routes::{PROTOCOLS, TABLES};
use super::fixture::FakeKernel;
use super::host::Host;

/// The command line of a capture's JSON listing of the IPv4 routes.
pub(super) const ROUTES4: &str = "ip -4 -json -details -N route show table all";
/// The command line of a capture's route dump.
pub(super) const SAVED4: &str = "ip -4 route save table all";
/// The command line of the printed complete listing, and the words a
/// printed listing by device opens with.
const COMPLETE: &str = "ip -4 -o route show table all";
const BY_DEVICE: &str = "ip -4 -o route show table all dev ";
/// The words the command line of a capture's JSON listing of a device's
/// IPv4 routes opens with, ahead of the device's name.
pub(super) const ROUTES4_BY: &str = "ip -4 -json -details -N route show table all dev ";

/// What iproute2 6.10.0 printed for [`ROUTES4`] on a host whose one
/// device holds one address, with the fixture's device `ens6` and its
/// addresses in the place of the host's: two routes of a table the host
/// numbers 10000, the routes of the main table that a DHCP client and the
/// kernel wrote, the local-table entries of the address, and the entries
/// of the loopback device.
pub(super) const LISTED: &str = concat!(
    r#"[{"type":"1","dst":"default","gateway":"10.0.1.1","dev":"ens6","table":"10000","protocol":"16","scope":"0","metric":512,"flags":[]},"#,
    r#"{"type":"1","dst":"10.0.1.0/24","dev":"ens6","table":"10000","protocol":"4","scope":"253","flags":[]},"#,
    r#"{"type":"1","dst":"default","gateway":"10.0.1.1","dev":"ens6","table":"254","protocol":"16","scope":"0","prefsrc":"10.0.1.5","metric":512,"flags":[]},"#,
    r#"{"type":"1","dst":"10.0.0.2","gateway":"10.0.1.1","dev":"ens6","table":"254","protocol":"16","scope":"0","prefsrc":"10.0.1.5","metric":512,"flags":[]},"#,
    r#"{"type":"1","dst":"10.0.1.0/24","dev":"ens6","table":"254","protocol":"2","scope":"253","prefsrc":"10.0.1.5","metric":512,"flags":[]},"#,
    r#"{"type":"1","dst":"10.0.1.1","dev":"ens6","table":"254","protocol":"16","scope":"253","prefsrc":"10.0.1.5","metric":512,"flags":[]},"#,
    r#"{"type":"2","dst":"10.0.1.5","dev":"ens6","table":"255","protocol":"2","scope":"254","prefsrc":"10.0.1.5","flags":[]},"#,
    r#"{"type":"3","dst":"10.0.1.255","dev":"ens6","table":"255","protocol":"2","scope":"253","prefsrc":"10.0.1.5","flags":[]},"#,
    r#"{"type":"2","dst":"127.0.0.0/8","dev":"lo","table":"255","protocol":"2","scope":"254","prefsrc":"127.0.0.1","flags":[]},"#,
    r#"{"type":"2","dst":"127.0.0.1","dev":"lo","table":"255","protocol":"2","scope":"254","prefsrc":"127.0.0.1","flags":[]},"#,
    r#"{"type":"3","dst":"127.255.255.255","dev":"lo","table":"255","protocol":"2","scope":"253","prefsrc":"127.0.0.1","flags":[]}]"#,
    "\n",
);

/// The lines the same build printed for `ip -4 -o route show table all`
/// on that host, the routes of [`LISTED`] in their order.
pub(super) const PRINTED: &str = concat!(
    "default via 10.0.1.1 dev ens6 table 10000 proto dhcp metric 512 \n",
    "10.0.1.0/24 dev ens6 table 10000 proto static scope link \n",
    "default via 10.0.1.1 dev ens6 proto dhcp src 10.0.1.5 metric 512 \n",
    "10.0.0.2 via 10.0.1.1 dev ens6 proto dhcp src 10.0.1.5 metric 512 \n",
    "10.0.1.0/24 dev ens6 proto kernel scope link src 10.0.1.5 metric 512 \n",
    "10.0.1.1 dev ens6 proto dhcp scope link src 10.0.1.5 metric 512 \n",
    "local 10.0.1.5 dev ens6 table local proto kernel scope host src 10.0.1.5 \n",
    "broadcast 10.0.1.255 dev ens6 table local proto kernel scope link src 10.0.1.5 \n",
    "local 127.0.0.0/8 dev lo table local proto kernel scope host src 127.0.0.1 \n",
    "local 127.0.0.1 dev lo table local proto kernel scope host src 127.0.0.1 \n",
    "broadcast 127.255.255.255 dev lo table local proto kernel scope link src 127.0.0.1 \n",
);

/// The word `ip` prints for each route type but unicast, with the number
/// `-N` prints for it.
const TYPES: [(&str, u8); 10] = [
    ("local", 2),
    ("broadcast", 3),
    ("anycast", 4),
    ("multicast", 5),
    ("blackhole", 6),
    ("unreachable", 7),
    ("prohibit", 8),
    ("throw", 9),
    ("nat", 10),
    ("xresolve", 11),
];
/// The flags of a route and of a next hop, in the order the tool prints
/// them.
const FLAGS: [&str; 11] = [
    "dead",
    "onlink",
    "pervasive",
    "offload",
    "trap",
    "notify",
    "linkdown",
    "unresolved",
    "rt_offload",
    "rt_trap",
    "rt_offload_failed",
];
/// The metrics of a route whose value is a number: the word the tool
/// prints for each, which is also the member's name, and the metric's
/// number in the kernel's message.
const METRICS: [(&str, u16); 14] = [
    ("mtu", 2),
    ("window", 3),
    ("rtt", 4),
    ("rttvar", 5),
    ("ssthresh", 6),
    ("cwnd", 7),
    ("advmss", 8),
    ("reordering", 9),
    ("hoplimit", 10),
    ("initcwnd", 11),
    ("rto_min", 13),
    ("initrwnd", 14),
    ("quickack", 15),
    ("fastopen_no_cookie", 17),
];
const FEATURES: u16 = 12;
const CONGESTION: u16 = 16;

/// The protocols the host of a case names in its own file, by words of
/// the tool among them, which `ip` holds no built-in name for: the
/// fixture's host numbers them from 210 on, in this order.
const HOST_PROTOCOLS: [&str; 23] = [
    "table", "metric", "dead", "via", "nexthop", "trap", "tos", "scope", "realms", "nhid",
    "linkdown", "encap", "src", "rtt", "rto_min", "realm", "my#proto", "lookup", "host", "café",
    "a", "x", "dev",
];
/// The types of service the host of a case names in its `rt_dsfield`,
/// each with its number.
const HOST_SERVICES: [(&str, u8); 4] = [
    ("bulk", 0x08),
    ("offload", 0x20),
    ("onlink", 0x24),
    ("AF11", 0x28),
];

/// The names `ip` holds built in for a route's protocol and for its
/// scope, each with its number (`lib/rt_names.c` of iproute2 6.2.0): the
/// tool prints a value under its name here where no names file names it.
const BUILTIN_PROTOCOLS: [(&str, u32); 21] = [
    ("unspec", 0),
    ("redirect", 1),
    ("kernel", 2),
    ("boot", 3),
    ("static", 4),
    ("gated", 8),
    ("ra", 9),
    ("mrt", 10),
    ("zebra", 11),
    ("bird", 12),
    ("dnrouted", 13),
    ("xorp", 14),
    ("ntk", 15),
    ("dhcp", 16),
    ("keepalived", 18),
    ("babel", 42),
    ("bgp", 186),
    ("isis", 187),
    ("ospf", 188),
    ("rip", 189),
    ("eigrp", 192),
];
const BUILTIN_SCOPES: [(&str, u32); 5] = [
    ("global", 0),
    ("site", 200),
    ("link", 253),
    ("host", 254),
    ("nowhere", 255),
];
/// The scope and the realms the host of a case names in its `rt_scopes`
/// and its `rt_realms`, each with its number: `ip` holds no built-in name
/// for them, and `-N` prints the number. Every other name of a scope or
/// a realm stands in the member as the listing spells it, which the tool
/// prints under `-N` for no value.
const HOST_SCOPES: [(&str, u32); 1] = [("lan", 100)];
const HOST_REALMS: [(&str, u32); 2] = [("inner", 5), ("outer", 6)];

/// The number of `word` in `names`, and the name of `number` there.
fn number_of(names: &[(&str, u32)], word: &str) -> Option<u32> {
    (names.iter().find(|(name, _)| *name == word)).map(|(_, number)| *number)
}

fn name_of(names: &[(&'static str, u32)], number: &str) -> Option<&'static str> {
    let number = number.parse::<u32>().ok()?;
    (names.iter().find(|(_, held)| *held == number)).map(|(name, _)| *name)
}

/// The number `-N` prints for `word`, a protocol as a printed line names
/// it: a number, a name `ip` holds built in, a name of the fixture's rule
/// table ([`PROTOCOLS`]) or a name of [`HOST_PROTOCOLS`].
fn protocol(word: &str) -> Option<u32> {
    let host = (HOST_PROTOCOLS.iter()).position(|name| *name == word);
    let host = host.and_then(|place| u32::try_from(210 + place).ok());
    number_of(&BUILTIN_PROTOCOLS, word)
        .or_else(|| number_of(&PROTOCOLS, word))
        .or(host)
        .or_else(|| word.parse().ok())
}

/// The realm `-N` prints for `word`, a realm as a printed line names it:
/// the number of a name of [`HOST_REALMS`], and every other word as it
/// stands.
fn realm(word: &str) -> String {
    number_of(&HOST_REALMS, word).map_or(word.to_owned(), |number| number.to_string())
}

/// The number of `word`, a type of service as a printed line names it:
/// `0x` and hexadecimal digits, or a name of [`HOST_SERVICES`].
fn service(word: &str) -> Option<u8> {
    let named = HOST_SERVICES.iter().find(|(name, _)| *name == word);
    let digits = word.strip_prefix("0x");
    (named.map(|(_, number)| *number)).or_else(|| u8::from_str_radix(digits?, 16).ok())
}

/// The words a capture records for `line`, a route of a printed listing
/// by device on the fixture's host, by the tool's two forms: the line's
/// words, with a protocol and a scope under the name `ip` holds built in
/// for its number, every other protocol as the number `-N` prints for it,
/// and a type of service as `0x` and two hexadecimal digits. Every other
/// word of a route stands in both forms alike.
pub(super) fn recorded(line: &str) -> String {
    let mut words: Vec<String> = line.split_ascii_whitespace().map(str::to_owned).collect();
    for at in 1..words.len() {
        let spelled = match words[at - 1].as_str() {
            "proto" => protocol(&words[at]).map(|number| {
                let number = number.to_string();
                name_of(&BUILTIN_PROTOCOLS, &number).map_or(number, str::to_owned)
            }),
            "scope" => name_of(&BUILTIN_SCOPES, &words[at]).map(str::to_owned),
            "tos" => service(&words[at]).map(|number| format!("{number:#04x}")),
            _ => None,
        };
        if let Some(spelled) = spelled {
            words[at] = spelled;
        }
    }
    words.join(" ")
}

/// One next hop of a printed multipath route.
#[derive(Debug, Default)]
struct Hop {
    /// The object of the hop's encapsulation, as the tool prints one
    /// from 6.3.0 on.
    encap: Option<String>,
    gateway: Option<String>,
    dev: Option<String>,
    weight: u32,
    flags: Vec<&'static str>,
}

/// One route of a printed listing, by what its words say.
#[derive(Debug)]
struct Printed {
    kind: u8,
    dst: String,
    nhid: Option<u32>,
    /// The member `from` behind the destination, where the line holds a
    /// source prefix, and the members `mark` and `uid` behind the flags
    /// and the realms, each led by a comma.
    from: String,
    marks: String,
    /// The object of the route's encapsulation, as the tool prints one
    /// from 6.3.0 on.
    encap: Option<String>,
    tos: Option<u8>,
    gateway: Option<String>,
    /// A gateway of the other family, behind `via inet6`.
    via6: Option<String>,
    dev: Option<String>,
    table: u32,
    protocol: u8,
    /// The scope as the member holds it: a number in a string.
    scope: String,
    src: Option<String>,
    /// The metric as the member holds it: a number, or the line's word in
    /// a string where that word is no number.
    metric: Option<String>,
    flags: Vec<&'static str>,
    /// The realms behind `realm` or `realms`, each as the listing spells
    /// it: the first where two stand, and the second or only one.
    realms: Option<(Option<String>, String)>,
    expires: Option<i64>,
    /// Each metric in listed order: its number in the kernel's message,
    /// whether it is locked, its JSON member with the value, and the
    /// bytes of its value in the message.
    metrics: Vec<(u16, bool, String, Vec<u8>)>,
    hops: Vec<Hop>,
}

/// The route that `line` prints, a line of `ip -4 -o route show`, on
/// `device` where the line stands in that device's listing, which prints
/// no `dev`. A route of a type the kernel gives no device (`blackhole`
/// and the types behind it) holds none: the tool before 6.10.0 prints
/// such a route in a listing by device, and the kernel's route names
/// none.
///
/// `None` for a line the reader cannot cut: one that holds no
/// destination, an attribute with no value, a word the reader has no
/// member for, as a name of a host's file it has no number for or a
/// word of the tool that no case's route held so far, and an
/// encapsulation whose words it cannot place. The tool prints no such
/// line as JSON, and the line stands in a listing as an element that is
/// no route ([`element`]). A case that means a route the reader cannot
/// cut scripts its JSON listing, [`ROUTES4`], itself.
fn printed(line: &str, device: Option<&str>) -> Option<Printed> {
    // The mark `ip -o` prints where a multipath route's line would break.
    let cut = words_of(line);
    let mut words = (cut.iter().map(String::as_str))
        .filter(|word| *word != "\\")
        .peekable();
    let first = words.next()?;
    let kind = TYPES.iter().find(|(name, _)| *name == first);
    let dst = match kind {
        Some(_) => words.next()?,
        None => first,
    };
    let mut route = Printed {
        kind: kind.map_or(1, |(_, number)| *number),
        dst: dst.to_owned(),
        nhid: None,
        from: String::new(),
        marks: String::new(),
        encap: None,
        tos: None,
        gateway: None,
        via6: None,
        dev: device
            .filter(|_| kind.is_none_or(|(_, number)| *number < 6))
            .map(str::to_owned),
        table: 254,
        protocol: 3,
        scope: "0".to_owned(),
        src: None,
        metric: None,
        flags: Vec::new(),
        realms: None,
        expires: None,
        metrics: Vec::new(),
        hops: Vec::new(),
    };
    while let Some(word) = words.next() {
        // The word behind `word`, which holds its value.
        macro_rules! value {
            () => {
                words.next()?
            };
        }
        let number = |digits: &str| digits.parse::<u32>().ok();
        let small = |number: Option<u32>| number.and_then(|number| u8::try_from(number).ok());
        if let Some(flag) = FLAGS.iter().find(|flag| **flag == word) {
            match route.hops.last_mut() {
                Some(hop) => hop.flags.push(flag),
                None => route.flags.push(flag),
            }
            continue;
        }
        if let Some((name, metric)) = METRICS.iter().find(|(name, _)| *name == word) {
            let locked = words.next_if_eq(&"lock").is_some();
            // A time prints in milliseconds, or in seconds with a fraction, and the tool's JSON
            // holds it in whole milliseconds. A value that is no number as the tool prints one
            // stands as a string, which the tool prints for no metric of these.
            let listed = value!();
            let timed = match (listed.strip_suffix("ms"), listed.strip_suffix('s')) {
                (Some(milliseconds), _) => milliseconds.parse::<f64>().ok(),
                (None, Some(seconds)) => seconds.parse::<f64>().ok().map(|held| held * 1000.0),
                _ => None,
            };
            let plain = listed
                .parse::<u32>()
                .ok()
                .filter(|held| held.to_string() == listed);
            let value = match (timed, plain) {
                (Some(milliseconds), _) => format!("{milliseconds:.0}").parse::<u32>().ok(),
                (None, plain) => plain,
            };
            // The kernel holds `rtt` in eighths and `rttvar` in fourths of what the tool prints.
            let kept = |value: u32| match *name {
                "rtt" => value.saturating_mul(8),
                "rttvar" => value.saturating_mul(4),
                _ => value,
            };
            let (member, bytes) = match value {
                Some(value) => (
                    format!("\"{name}\":{value}"),
                    kept(value).to_ne_bytes().to_vec(),
                ),
                None => (format!("\"{name}\":{}", quoted(listed)), vec![0; 4]),
            };
            route.metrics.push((*metric, locked, member, bytes));
            continue;
        }
        match word {
            "nexthop" => route.hops.push(Hop {
                weight: 1,
                ..Hop::default()
            }),
            "via" => {
                let gateway = value!();
                let family6 = gateway == "inet6";
                let gateway = if family6 { value!() } else { gateway }.to_owned();
                match (route.hops.last_mut(), family6) {
                    (Some(hop), false) => hop.gateway = Some(gateway),
                    (None, false) => route.gateway = Some(gateway),
                    (None, true) => route.via6 = Some(gateway),
                    (Some(_), true) => return None,
                }
            }
            "dev" => {
                let dev = Some(value!().to_owned());
                match route.hops.last_mut() {
                    Some(hop) => hop.dev = dev,
                    None => route.dev = dev,
                }
            }
            "weight" => route.hops.last_mut()?.weight = number(value!())?,
            "nhid" => route.nhid = Some(number(value!())?),
            "tos" => route.tos = Some(service(value!())?),
            "table" => {
                let table = value!();
                let table = number_of(&TABLES, table).or_else(|| table.parse().ok());
                route.table = table?;
            }
            "proto" => route.protocol = small(protocol(value!()))?,
            // A scope under a name `ip` holds built in, or under the name of the host's file,
            // stands as its number, and every other word as the listing spells it.
            "scope" => {
                let scope = value!();
                let number =
                    number_of(&BUILTIN_SCOPES, scope).or_else(|| number_of(&HOST_SCOPES, scope));
                route.scope = number.map_or(scope.to_owned(), |number| number.to_string());
            }
            "src" => route.src = Some(value!().to_owned()),
            "metric" => {
                let metric = value!();
                let plain = metric
                    .parse::<u32>()
                    .is_ok_and(|held| held.to_string() == metric);
                route.metric = Some(if plain {
                    metric.to_owned()
                } else {
                    quoted(metric)
                });
            }
            "from" => route.from = format!(",\"from\":{}", quoted(value!())),
            "mark" | "uid" => {
                let _ = write!(route.marks, ",\"{word}\":{}", number(value!())?);
            }
            "realm" => route.realms = Some((None, realm(value!()))),
            // A pair of realms with no slash names no first realm: the member holds an empty one.
            "realms" => {
                let realms = value!();
                let (from, to) = realms.split_once('/').unwrap_or(("", realms));
                route.realms = Some((Some(realm(from)), realm(to)));
            }
            "expires" => {
                let seconds = value!().strip_suffix("sec");
                let seconds = seconds.and_then(|seconds| seconds.parse().ok());
                route.expires = Some(seconds?);
            }
            "congctl" => {
                let locked = words.next_if_eq(&"lock").is_some();
                let algorithm = value!();
                let member = format!("\"congestion\":{}", quoted(algorithm));
                let bytes = [algorithm.as_bytes(), &[0]].concat();
                route.metrics.push((CONGESTION, locked, member, bytes));
            }
            "features" => {
                let locked = words.next_if_eq(&"lock").is_some();
                let mut bits = 0u32;
                let mut members = Vec::new();
                while let Some(feature) =
                    words.next_if(|word| matches!(*word, "ecn" | "tcp_usec_ts"))
                {
                    bits |= if feature == "ecn" { 1 } else { 1 << 4 };
                    members.push(format!("\"{feature}\":null"));
                }
                // The features the tool holds no name for print as one number in hexadecimal.
                if let Some(rest) = words.next_if(|word| word.starts_with("0x")) {
                    let digits = u32::from_str_radix(&rest[2..], 16);
                    bits |= digits.ok()?;
                    members.push(format!("\"features\":{}", quoted(rest)));
                }
                if members.is_empty() {
                    return None;
                }
                (route.metrics).push((
                    FEATURES,
                    locked,
                    members.join(","),
                    bits.to_ne_bytes().to_vec(),
                ));
            }
            "encap" => {
                let kind = value!();
                let mut members = vec![format!("\"encap_type\":{}", quoted(kind))];
                // The words the tool prints for a block of this kind, each with one value, in
                // the tool's order; an `mpls` block prints its label alone.
                let keys: &[&str] = match kind {
                    "ip" => &[
                        "id",
                        "src",
                        "dst",
                        "ttl",
                        "tos",
                        "geneve_opts",
                        "vxlan_opts",
                        "erspan_opts",
                    ],
                    "ip6" => &["id", "src", "dst", "hoplimit", "tc"],
                    "bpf" => &["in", "out", "xmit", "headroom"],
                    "seg6" => &["mode", "segs", "lookup"],
                    "seg6local" => &["action", "table", "vrftable", "endpoint", "iif", "oif"],
                    "mpls" => {
                        members.push(format!("\"dst\":{}", quoted(value!())));
                        &[]
                    }
                    _ => return None,
                };
                for key in keys {
                    if words.next_if_eq(key).is_none() {
                        continue;
                    }
                    // A segment list prints its count and then its segments between brackets.
                    if *key == "segs" {
                        let (_count, _open) = (value!(), value!());
                        let mut segments = Vec::new();
                        while let Some(segment) = words.next_if(|word| *word != "]") {
                            segments.push(quoted(segment));
                        }
                        let _close = value!();
                        members.push(format!("\"segs\":[{}]", segments.join(",")));
                        continue;
                    }
                    let held = value!();
                    let held = match held.parse::<u64>() {
                        Ok(number) if !matches!(*key, "table" | "vrftable") => number.to_string(),
                        _ => quoted(held),
                    };
                    members.push(format!("\"{key}\":{held}"));
                }
                let encap = Some(format!("{{{}}}", members.join(",")));
                match route.hops.last_mut() {
                    Some(hop) => hop.encap = encap,
                    None => route.encap = encap,
                }
            }
            _ => return None,
        }
    }
    // A next hop of a listing by device stands on that device where its words name none, and a
    // route with next hops names its devices in them alone.
    for hop in &mut route.hops {
        hop.dev = hop.dev.take().or_else(|| device.map(str::to_owned));
    }
    if !route.hops.is_empty() {
        route.dev = None;
    }
    Some(route)
}

/// The element of a JSON listing for `route`, a printed line as
/// [`printed`] read it: the route's object, or `null` for a line it
/// could not cut, an element that is no route.
fn element(route: Option<&Printed>) -> String {
    route.map_or_else(|| "null".to_owned(), Printed::object)
}

impl Printed {
    /// The route's object of the JSON listing.
    fn object(&self) -> String {
        let flags = |flags: &[&str]| {
            let printed: Vec<String> = (FLAGS.iter())
                .filter(|flag| flags.contains(flag))
                .map(|flag| quoted(flag))
                .collect();
            format!("\"flags\":[{}]", printed.join(","))
        };
        let mut route = format!("{{\"type\":\"{}\",\"dst\":{}", self.kind, quoted(&self.dst));
        route += &self.from;
        if let Some(nhid) = self.nhid {
            let _ = write!(route, ",\"nhid\":{nhid}");
        }
        if let Some(encap) = &self.encap {
            let _ = write!(route, ",\"encap\":{encap}");
        }
        if let Some(tos) = self.tos {
            let _ = write!(route, ",\"tos\":\"{tos:#04x}\"");
        }
        if let Some(gateway) = &self.gateway {
            let _ = write!(route, ",\"gateway\":{}", quoted(gateway));
        }
        if let Some(host) = &self.via6 {
            let _ = write!(
                route,
                ",\"via\":{{\"family\":\"inet6\",\"host\":{}}}",
                quoted(host)
            );
        }
        if let Some(dev) = &self.dev {
            let _ = write!(route, ",\"dev\":{}", quoted(dev));
        }
        let _ = write!(
            route,
            ",\"table\":\"{}\",\"protocol\":\"{}\",\"scope\":{}",
            self.table,
            self.protocol,
            quoted(&self.scope)
        );
        if let Some(src) = &self.src {
            let _ = write!(route, ",\"prefsrc\":{}", quoted(src));
        }
        if let Some(metric) = &self.metric {
            let _ = write!(route, ",\"metric\":{metric}");
        }
        let _ = write!(route, ",{}", flags(&self.flags));
        route += &self.marks;
        match &self.realms {
            None => {}
            Some((None, to)) => {
                let _ = write!(route, ",\"flow\":{{\"to\":{}}}", quoted(to));
            }
            Some((Some(from), to)) => {
                let flow = format!("\"from\":{},\"to\":{}", quoted(from), quoted(to));
                let _ = write!(route, ",\"flow\":{{{flow}}}");
            }
        }
        if let Some(expires) = self.expires {
            let _ = write!(route, ",\"expires\":{expires}");
        }
        if !self.metrics.is_empty() {
            let members: Vec<&str> = (self.metrics.iter())
                .map(|(_, _, member, _)| member.as_str())
                .collect();
            let _ = write!(route, ",\"metrics\":[{{{}}}]", members.join(","));
        }
        if !self.hops.is_empty() {
            let hops: Vec<String> = (self.hops.iter())
                .map(|hop| {
                    let mut printed = String::from("{");
                    if let Some(encap) = &hop.encap {
                        let _ = write!(printed, "\"encap\":{encap},");
                    }
                    if let Some(gateway) = &hop.gateway {
                        let _ = write!(printed, "\"gateway\":{},", quoted(gateway));
                    }
                    let dev = quoted(hop.dev.as_deref().unwrap_or("*"));
                    let _ = write!(printed, "\"dev\":{dev},\"weight\":{},", hop.weight);
                    printed + &flags(&hop.flags) + "}"
                })
                .collect();
            let _ = write!(route, ",\"nexthops\":[{}]", hops.join(","));
        }
        route + "}"
    }

    /// The route's message of the route dump, on the device at the
    /// interface index `index`, as the line the binder's reader of a dump
    /// takes (`saved::lines`).
    fn message(&self, index: u32) -> String {
        message(&Message {
            kind: self.kind,
            destination: destination(&self.dst),
            tos: self.tos.unwrap_or(0),
            table: self.table,
            metric: (self.metric.as_deref()).map_or(0, |metric| metric.parse().unwrap_or(0)),
            device: Some(index),
            metrics: (self.metrics.iter())
                .map(|(number, locked, _, value)| (*number, *locked, value.clone()))
                .collect(),
        })
    }
}

/// The address and the prefix length of `dst`, a destination as the tool
/// prints it: `default`, an address with its prefix length, or an address
/// alone for a host route.
fn destination(dst: &str) -> (std::net::Ipv4Addr, u8) {
    if dst == "default" {
        return (std::net::Ipv4Addr::UNSPECIFIED, 0);
    }
    let (address, length) = dst.split_once('/').unwrap_or((dst, "32"));
    let read = (address.parse().ok()).zip(length.parse().ok());
    read.unwrap_or_else(|| panic!("{dst:?} is no destination of an IPv4 route"))
}

/// What a route's message of a route dump holds for the cases.
pub(super) struct Message {
    pub(super) kind: u8,
    pub(super) destination: (std::net::Ipv4Addr, u8),
    pub(super) tos: u8,
    pub(super) table: u32,
    pub(super) metric: u32,
    pub(super) device: Option<u32>,
    /// Each metric: its number, whether it is locked, and its value's
    /// bytes.
    pub(super) metrics: Vec<(u16, bool, Vec<u8>)>,
}

/// The line of the route dump for `route`, a message of `RTM_NEWROUTE` as
/// the kernel lays one out: the header of sixteen bytes with its sequence
/// number and its port as zeros, the route's twelve bytes, and the
/// attributes `RTA_TABLE`, `RTA_DST` where the destination holds a bit,
/// `RTA_PRIORITY` where the metric is not zero, `RTA_METRICS` where the
/// route holds a metric, with `RTAX_LOCK` first where one is locked, and
/// `RTA_OIF`; each number in the host's byte order and the destination in
/// the network's.
pub(super) fn message(route: &Message) -> String {
    fn attribute(kind: u16, payload: &[u8]) -> Vec<u8> {
        let length = u16::try_from(4 + payload.len()).unwrap();
        let mut attribute = [&length.to_ne_bytes()[..], &kind.to_ne_bytes(), payload].concat();
        attribute.resize(attribute.len().next_multiple_of(4), 0);
        attribute
    }
    let (address, length) = route.destination;
    // The table's own byte holds a table above 255 as the number 252, and the attribute holds it whole.
    let table = u8::try_from(route.table).unwrap_or(252);
    let mut body = vec![2, length, 0, route.tos, table, 3, 0, route.kind, 0, 0, 0, 0];
    body.extend(attribute(15, &route.table.to_ne_bytes()));
    if length > 0 {
        body.extend(attribute(1, &address.octets()));
    }
    if route.metric != 0 {
        body.extend(attribute(6, &route.metric.to_ne_bytes()));
    }
    if !route.metrics.is_empty() {
        let locks = (route.metrics.iter())
            .filter(|(_, locked, _)| *locked)
            .fold(0u32, |locks, (number, ..)| locks | 1 << number);
        let mut metrics = Vec::new();
        if locks != 0 {
            metrics.extend(attribute(1, &locks.to_ne_bytes()));
        }
        for (number, _, value) in &route.metrics {
            metrics.extend(attribute(*number, value));
        }
        body.extend(attribute(8, &metrics));
    }
    if let Some(device) = route.device {
        body.extend(attribute(4, &device.to_ne_bytes()));
    }
    let length = u32::try_from(16 + body.len()).unwrap();
    let header = [
        &length.to_ne_bytes()[..],
        &24u16.to_ne_bytes(),
        &0x22u16.to_ne_bytes(),
        &[0; 8],
    ];
    let mut line: String = (header.concat().iter().chain(&body))
        .map(|byte| format!("{byte:02x}"))
        .collect();
    line.push('\n');
    line
}

/// The words of `line`, a route of a printed listing, which ASCII white
/// space parts. A word between double quotes is one word with the white
/// space it holds, and without the quotes: the cases write a program's
/// annotation so, since the tool prints one as it stands and a printed
/// line does not say where it ends.
fn words_of(line: &str) -> Vec<String> {
    let (mut words, mut word) = (Vec::new(), String::new());
    // Whether the scan stands inside quotes, and whether the word in hand opened with one.
    let (mut inside, mut opened) = (false, false);
    for character in line.chars() {
        match character {
            '"' => (inside, opened) = (!inside, true),
            parting if parting.is_ascii_whitespace() && !inside => {
                if opened || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                opened = false;
            }
            held => word.push(held),
        }
    }
    if opened || !word.is_empty() {
        words.push(word);
    }
    words
}

/// The routes of `listing`, a printed route listing, each as one line: a
/// line feed outside double quotes ends a line, a line that opens with
/// white space holds the next hops of the multipath route on the line
/// ahead of it, as the tool prints them outside `-o`, and a line of white
/// space alone holds nothing.
fn joined(listing: &str) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut inside = false;
    for character in listing.chars() {
        inside ^= character == '"';
        match character {
            '\n' if !inside => lines.push(String::new()),
            held => lines.last_mut().unwrap().push(held),
        }
    }
    let mut routes: Vec<String> = Vec::new();
    for line in lines.iter().filter(|line| !line.trim().is_empty()) {
        match routes.last_mut() {
            Some(route) if line.starts_with(char::is_whitespace) => *route += line,
            _ => routes.push(line.clone()),
        }
    }
    routes
}

/// The fixture's kernel over `host` with the other forms of its printed
/// IPv4 route listings scripted ([`list`]).
pub(super) fn kernel(host: &Host) -> FakeKernel {
    let kernel = FakeKernel::new(host);
    list(&kernel);
    kernel
}

/// The routes a host holds whose tool prints `by_device`, each a
/// device's name with its printed listing, and `complete`, the printed
/// complete listing: the routes of each device's listing, in the devices'
/// order by name, and behind them each route of `complete` that is no
/// copy of one of those. A copy holds the same words with `dev` and the
/// device's name among them, and stands for one route of the listing by
/// device: a second line of those words is a route of its own. The two
/// flags of a link's state, `linkdown` and `dead`, count for no copy, and
/// a route holds those its copy of the complete listing holds: a case
/// that scripts one in the complete listing alone means a host whose tool
/// prints it.
///
/// A host's complete listing holds each route of each device, so a case
/// that scripts a route in a listing by device alone scripts a host that
/// holds it, and the complete JSON listing holds it. A case that scripts
/// a route in the complete listing alone scripts two listings that
/// disagree, and the JSON listing by device lacks the route
/// ([`listed_by`]).
///
/// A line the reader cannot cut stands in its place as no route
/// ([`printed`]), and a line of a listing by device that names a device
/// itself, which the tool prints in no such listing, keeps that name.
fn routes(by_device: &[(&str, &str)], complete: &str) -> Vec<Option<Printed>> {
    let words = |line: &str| -> Vec<String> {
        let mut words: Vec<String> = (line.split_ascii_whitespace())
            .filter(|word| !matches!(*word, "linkdown" | "dead"))
            .map(str::to_owned)
            .collect();
        words.sort();
        words
    };
    let mut by_device = by_device.to_vec();
    by_device.sort_unstable();
    let mut routes = Vec::new();
    // The words of each route of a listing by device as the complete listing prints them, and
    // whether a line of the complete listing stands for the route.
    let mut own: Vec<(Vec<String>, bool)> = Vec::new();
    for (device, output) in by_device {
        for line in joined(output) {
            let route = printed(&line, Some(device));
            let named = printed(&line, None).is_some_and(|route| route.dev.is_some());
            // The complete listing prints a route of no device as the listing by device does.
            let copied = match route.as_ref().and_then(|route| route.dev.as_ref()) {
                Some(_) if !named => words(&format!("{line} dev {device}")),
                _ => words(&line),
            };
            own.push((copied, false));
            routes.push(route);
        }
    }
    for line in joined(complete) {
        let copy = words(&line);
        match (own.iter()).position(|(words, claimed)| !claimed && *words == copy) {
            Some(copied) => {
                own[copied].1 = true;
                if let (Some(route), Some(copy)) = (&mut routes[copied], printed(&line, None)) {
                    route.flags = copy.flags;
                }
            }
            None => routes.push(printed(&line, None)),
        }
    }
    routes
}

/// What the tool prints for [`ROUTES4`] on a host whose printed listings
/// are `by_device`, each a device's name with its listing, and
/// `complete`: one array and a newline ([`routes`]).
pub(super) fn listed(by_device: &[(&str, &str)], complete: &str) -> String {
    let objects: Vec<String> = (routes(by_device, complete).iter())
        .map(|route| element(route.as_ref()))
        .collect();
    format!("[{}]\n", objects.join(","))
}

/// What the tool prints for the JSON listing by `device`, whose printed
/// listing is `output`: one array and a newline, each route without a
/// `dev`, which the tool prints in no route of a listing by device; a
/// line that names a device itself keeps it, and a line the reader
/// cannot cut is an element that is no route ([`printed`]).
pub(super) fn listed_by(device: &str, output: &str) -> String {
    let objects: Vec<String> = (joined(output).iter())
        .map(|line| {
            let named = printed(line, None).and_then(|route| route.dev);
            let route = printed(line, Some(device)).map(|route| Printed {
                dev: named,
                ..route
            });
            element(route.as_ref())
        })
        .collect();
    format!("[{}]\n", objects.join(","))
}

/// Scripts for `kernel` the JSON listing of the IPv4 routes
/// ([`ROUTES4`]), the JSON listing by each device a printed listing by
/// device stands for ([`ROUTES4_BY`]) and the route dump ([`SAVED4`]), of
/// the printed IPv4 route listings `kernel` holds at this call, by device
/// and complete ([`routes`]). The dump holds the message of each route of
/// a fixture device's own listing that holds a metric. A listing by the
/// name the tool gives an interface index, `if` and the index, is a
/// release's and stands for no further device. Where a case scripted one
/// of the printed listings as a run that fails, the JSON listings fail as
/// well. Each device a route names that the fixture's host does not hold
/// gets a link in the listing of the links and the IPv4 rules, at the
/// interface indexes from 2001 on.
///
/// A case that changes a printed route listing calls this again before
/// the capture it means, or scripts the listing through [`script`].
pub(super) fn list(kernel: &FakeKernel) {
    let mut listings: Vec<(String, Option<String>)> = Vec::new();
    let mut complete = Some(String::new());
    for (line, output) in kernel.outputs.borrow().iter() {
        if line == COMPLETE {
            complete.clone_from(output);
        } else if let Some(device) = line.strip_prefix(BY_DEVICE) {
            let index =
                (device.strip_prefix("if")).is_some_and(|index| index.parse::<u32>().is_ok());
            if !index {
                listings.push((device.to_owned(), output.clone()));
            }
        }
    }
    let failed = complete.is_none() || listings.iter().any(|(_, output)| output.is_none());
    if failed {
        let mut outputs = kernel.outputs.borrow_mut();
        outputs.insert(ROUTES4.to_owned(), None);
        for (device, _) in listings {
            outputs.insert(format!("{ROUTES4_BY}{device}"), None);
        }
        return;
    }
    let printed: Vec<(&str, &str)> = (listings.iter())
        .map(|(device, output)| (device.as_str(), output.as_deref().unwrap_or_default()))
        .collect();
    let routes = routes(&printed, complete.as_deref().unwrap_or_default());
    let held = kernel.links();
    let mut dump = String::new();
    for route in routes.iter().flatten() {
        let names = (route.dev.iter()).chain(route.hops.iter().filter_map(|hop| hop.dev.as_ref()));
        for name in names {
            let mut addressed = kernel.addressed.borrow_mut();
            if held.iter().all(|link| link.name != *name) && !addressed.contains_key(name) {
                let index = 2001 + u32::try_from(addressed.len()).unwrap();
                let link = fake_links::Link::ether(index, name, "0a:00:00:00:20:01");
                addressed.insert(name.clone(), link);
            }
        }
        let index = (route.dev.as_ref())
            .and_then(|name| held.iter().find(|link| link.name == *name))
            .map(|link| link.index);
        if let (Some(index), false) = (index, route.metrics.is_empty()) {
            dump.push_str(&route.message(index));
        }
    }
    let objects: Vec<String> = (routes.iter())
        .map(|route| element(route.as_ref()))
        .collect();
    let mut outputs = kernel.outputs.borrow_mut();
    outputs.insert(
        ROUTES4.to_owned(),
        Some(format!("[{}]\n", objects.join(","))),
    );
    for (device, output) in printed {
        outputs.insert(
            format!("{ROUTES4_BY}{device}"),
            Some(listed_by(device, output)),
        );
    }
    outputs.insert(SAVED4.to_owned(), Some(dump));
}

/// Scripts `output` as what `kernel` prints for `line`, a printed IPv4
/// route listing, and the other forms of the kernel's routes with it
/// ([`list`]).
pub(super) fn script(kernel: &FakeKernel, line: &str, output: Option<String>) {
    (kernel.outputs.borrow_mut()).insert(line.to_owned(), output);
    list(kernel);
}

/// The capture of `netdev` on `host` through `kernel`, with the other
/// forms of the printed IPv4 route listings `kernel` holds at this call
/// scripted first ([`list`]): the capture of a host whose tool prints the
/// case's printed routes in each form.
pub(super) fn net_state(
    host: &Host,
    kernel: &FakeKernel,
    netdev: &str,
) -> Result<super::eni::NetState, super::eni::EniError> {
    list(kernel);
    host.net_state(kernel, netdev)
}

/// Queues for `kernel` what the tool prints for the IPv4 routes on each
/// of the next captures of `device`: the JSON listing of every table and
/// the JSON listing by the device, of a host whose printed listing by
/// the device is the next of `listings` and whose printed complete
/// listing is `complete` ([`routes`]).
pub(super) fn queue(kernel: &FakeKernel, device: &str, listings: &[&str], complete: &str) {
    let every = (listings.iter()).map(|listing| Some(listed(&[(device, listing)], complete)));
    let own = (listings.iter()).map(|listing| Some(listed_by(device, listing)));
    let mut queued = kernel.queued.borrow_mut();
    queued.insert(ROUTES4.to_owned(), every.collect());
    queued.insert(format!("{ROUTES4_BY}{device}"), own.collect());
}
