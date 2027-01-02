//! The closed form of what the binder reads of `ip`: the line of `ip -V`
//! and the JSON of a listing.
//!
//! One check refuses every text outside the form ahead of any reading:
//! [`admitted`] for the tool's version and [`arrays`] for a listing's
//! output. A text the check refuses is read for nothing. A bind reads the
//! version's line, its capture's address listing, the three listings of
//! its capture's IPv6 program (the host's links, routes and rules), the
//! two listings of its capture's program of the IPv4 routes (every route
//! of the host, and the routes of the device), the
//! two listings of its capture's program of the links and the IPv4 rules
//! and
//! each listing of the
//! ENI's neighbor entries and the output of each run of a neighbor
//! read's keyed proxy lookups, and fails closed on each; a release that
//! restores an ENI reads that line and each of its two link listings, and
//! fails its `network` step on any of them with the
//! record kept. The form is narrower than JSON: it is what the JSON writer
//! of iproute2 prints from 6.2.0 to 6.10.0, without `-pretty`, for a
//! listing the binder decides from.
//!
//! | Text | Taken | Refused |
//! |---|---|---|
//! | The line of `ip -V` | `ip utility, iproute2-X.Y.Z` and a newline, alone or with `, libbpf ` and one, two or three numbers divided by dots (`A`, `A.B` or `A.B.C`) ahead of the newline, each number a decimal number with no sign and no leading zero, the tool's version at or above [`FLOOR`] as three numbers | every other text; a lower version |
//! | A listing's output | one array for each command the process was fed, each closed by one newline; arrays, objects, strings, numbers in JSON's form, `true`, `false` and `null`, with no space between them, nested [`DEPTH`] deep at most | a raw control byte in a string; an escape other than the seven the tool prints (`\"`, `\\`, `\b`, `\f`, `\n`, `\r`, `\t`); a member name twice in one object; a number with a leading zero or a leading plus sign, and a word that is no number, as a bare hexadecimal word; text behind an array's close; deeper nesting; another count of arrays |
//! | A link object | `ifindex` an unsigned whole number that fits 32 bits, `ifname` a string, `altnames` absent or an array of strings; every other member unread | one of the three of another type, or `ifindex` or `ifname` absent; an `ifindex` with a sign, a fraction or an exponent; an element that is no object; two objects with one `ifindex` |
//! | The link object at a release's interface index | as every link object, and `link_type` and `address`, each a string | one of the two absent or of another type |
//! | The object of an address listing | one object in the array, a link object whose `ifname` is the device the listing was asked for, with `addr_info` an array | another count of objects; another `ifname`; `addr_info` absent or of another type |
//! | An address of `addr_info` | an object whose `family` is `inet6`, with `local` an IPv6 address, and of the others `prefixlen` an unsigned whole number of 128 at the most, `scope` and `protocol` each a string, `metric` an unsigned whole number, every member the row does not name that is `true`, as the tool prints each state of an address, and `valid_life_time` and `preferred_life_time` each a number; an object whose `family` is `inet`, with `label` the device's name, `local` an IPv4 address outside 127.0.0.0/8, `prefixlen` an unsigned whole number of 32 at the most and `scope`; and of the others `metric` an unsigned whole number that fits 32 bits, `broadcast` an IPv4 address, `noprefixroute`, `secondary` and `dynamic` each `true`, and `valid_life_time` and `preferred_life_time` each a number | an element that is no object; another `family` or none; another `label` or none; `address`, a peer's; `deprecated`; every member this row does not name, as `anycast`, `protocol` and `tentative`; a named member of another type; in an `inet` object `local`, `prefixlen` or `scope` absent; in an `inet6` object, which needs `local` alone, `local` absent, a member its part of the row names under another type, `true` among them, and every other member that is not `true`, as `address`, `label` and `anycast` |
//! | The `scope` of an address under `-N` | the string `0`, the number of the global scope | every other value; `scope` absent |
//! | An entry of a neighbor listing | `dst` an IPv4 address in a string; `lladdr` absent or a string; `state` absent or an array of strings; `protocol` absent or a string; `dev` absent or a string; `proxy` read by its presence, whatever it holds; every other member unread | an element that is no object; `dst` absent, of another type or no IPv4 address; `lladdr`, `state`, `protocol` or `dev` of another type |
//! | The listing of one device's ordinary entries | each entry in its row, its `dev` absent, as the tool prints none in a listing asked by a device, or the name the listing was asked by | a `dev` of another name; a `dst` that an earlier entry of the array holds, with the same members or others |
//! | The listing of every device's proxy entries, and the array of one keyed lookup of a proxy entry | each entry in its row and with `proxy`, its `dev` absent for an entry of no device, which a lookup for any device matches, and else the name of its device | an entry without `proxy`; a `dst` that an earlier entry of the array holds for the same device, or for none where the entry has none |
//! | A route object of `ip -json -details -N route show table all` | `dst` a string; `type`, `table`, `protocol` and `scope` numbers in strings, each present; `dev` absent or a string; `encap` absent or an object, in a route and in an item of `nexthops`; `nexthops` absent or an array of objects, each with `dev` a string; `metric` absent or an unsigned whole number that fits 32 bits; `flags` absent or an array of strings; `gateway`, `prefsrc` and `tos` each absent or a string; `via` absent or an object with the strings `family` and `host`; `flow` absent or an object with the string `to` and, absent or a string, `from`; `nhid` absent or an unsigned whole number that fits 32 bits; `metrics` absent or an array of one object; every other member unread by the row | an element that is no object; one of those members of another type, as a `metric` or an `nhid` with a sign, a fraction or an exponent or past 32 bits; `type`, `dst`, `table`, `protocol` or `scope` absent, as each route of a listing of one table lacks `table`; a string `encap`, the form of 6.2.0, which prints the encapsulation's own members beside the route's, where a second `dst` is a member name twice and the output's row refuses it |
//! | A route's device | the name in `dev`, and in each item of `nexthops`, is the `ifname` of exactly one object of the link array the read joins the routes to; that object's `ifindex` decides whose route it is. For the IPv6 routes the array is the one the same `ip` process printed ahead of them. For the IPv4 routes, whose listing is a strict one and so a command of its own process, it is the array of the capture's program of the links and the IPv4 rules, under a count of the host's uevents that stood still across both | a name that no object or two objects carry |
//! | A rule object of `ip -json -details -N rule show` | `priority` an unsigned whole number that fits 32 bits; `src` a string; `dst`, `iif` and `oif` each absent or a string; `iif_detached` and `oif_detached`, the kernel's mark that the rule is attached to no device by the name beside it, each absent, `null`, as the tool prints it, or `true`; `table` absent or a number in a string; `not` absent or `null`, as the tool prints it; `srclen` and `dstlen` each absent or an unsigned whole number that fits 32 bits; every other member unread | an element that is no object; one of those members of another type; `priority` or `src` absent |
//!
//! The route row holds each route of a listing, whichever device it
//! names. What a route of the ENI may hold beside the row's members is
//! the judgment of the read that takes the listing: a capture admits an
//! IPv6 route of the device only where it is one of the kernel's own
//! entries, member for member, and an IPv4 route of the device only where
//! each of its members is one of the attributes a release replays. It
//! refuses an IPv4 route on whatever device whose encapsulation, or a next
//! hop's, names a program ([`Route::annotated`]).
//!
//! A number the binder reads is an unsigned whole number. A member it does
//! not read may hold any number of JSON's form: the tool prints a bridge's
//! timers as fractions under `-details`, and the `link_netnsid` of a link
//! whose peer's namespace has no id as `-1`, and a host with either binds
//! and releases as it does without them.
//!
//! The tool runner judges the run itself ahead of this form: a listing run
//! that ends with another status than 0, with a byte on its standard
//! error or with an output that is no UTF-8 fails
//! ([`Running::listing`](super::tool::Running::listing)), so the text read
//! here is the tool's bytes as it wrote them.
//!
//! [`DEPTH`] is the depth of the deepest listing the form takes, a route
//! listing that the tool prints under `-json -details` from 6.3.0 on, in
//! two shapes. One is the array of routes, a route, its `nexthops` array,
//! a next hop, that hop's `encap` object, the `srh` object of a
//! `seg6local` encapsulation and its `segs` array. The other, for an `ip`
//! or `ip6` encapsulation with options, is the same down to the `encap`
//! object, then the array `geneve_opts`, `vxlan_opts` or `erspan_opts`
//! and an option's object. At 6.2.0 the tool prints an encapsulation's
//! members beside the next hop's own, and both shapes end at a sixth
//! container. A link listing under `-json -details` without `-statistics`
//! reaches a sixth at both ends of that range of releases: the array of
//! devices, a device, its `xdp`
//! object, that object's `attached` array, an element of it and the
//! element's `prog` object. A VLAN's priority map, a CAN device's `tdc`
//! block under `data_bittiming` and a virtual function's `vlan_list` reach
//! the same depth. One link listing reaches the seventh, and the form
//! takes it as it takes every listing at the bound:
//! for a CAN FD device whose driver gives TDC constants the tool prints,
//! inside `linkinfo` and `info_data`, the object `data_bittiming_const`,
//! its `tdc` object and inside that an object for each of `tdcv`, `tdco`
//! and `tdcf`, none of which the binder reads. An address listing holds its device's object as a link
//! listing prints it, with `addr_info` beside the other members: the
//! array of addresses stands third and an address fourth, under the
//! bound. A neighbor listing nests three deep: the array of entries, an
//! entry and its `state` array. A rule listing nests two deep, the array
//! of rules and a rule.
//!
//! One more text the tool prints for a valid host stands outside the form: a
//! control byte in a string of a device,
//! as its name or its alias, other than the five the tool escapes, which
//! the tool prints raw. While it stands, a release on that host fails its
//! `network` step at the first link listing, and a bind refuses: at its
//! capture, with `ip`, whichever device it is, since the capture's
//! program of the links and the IPv4 rules lists every link on every
//! host, as its IPv6 program does on a host with IPv6; and at its
//! neighbor read, with `neighbors`, where a proxy
//! entry stands on the device, whose name the proxy listing prints as
//! the entry's `dev`.
//!
//! An address listing is asked of one device, by name, with no family
//! word: under `-4` the tool leaves a device with no IPv4 address out of
//! the listing, and the array would hold no object to read `addr_info`
//! from. The object then holds the device's IPv6 addresses beside the
//! IPv4 ones; the capture takes those from the kernel's own table and
//! reads the local address of each `inet6` object as a second view of
//! them, which it holds against the table. In one `ip` process an address listing
//! behind a link listing prints no `addr_info`: the member is required, so
//! such a listing is refused and not read as a device with no address.

use std::fmt;
use std::fmt::Write as _;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};

use super::canonical_number;
use super::eni::parse_mac;

/// The lowest iproute2 whose `ip` the binder runs under. The three numbers
/// compare in order, so 6.10.0 stands above 6.2.0: 6 = 6 and 10 > 2. It
/// stands above the releases whose `ip` copies a host route's destination
/// onto itself as it prints a route, 5.12.0 to 6.1.0 by the upstream
/// tags, which leaves what such a tool prints there undefined; 6.2.0
/// formats that text in a buffer of its own.
pub(crate) const FLOOR: Version = Version(6, 2, 0);

/// The most containers, arrays and objects, a listing nests, the array of
/// its command included.
pub(crate) const DEPTH: usize = 7;

/// The version an `ip -V` line names, as its three numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version(pub(crate) u32, pub(crate) u32, pub(crate) u32);

/// Why a text of `ip` is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The output of `ip -V` is not the one line of its form.
    VersionLine,
    /// The tool is this version, below [`FLOOR`].
    Below(Version),
    /// The listing's output leaves the closed form at byte `at`.
    Form { at: usize, what: &'static str },
    /// An element of a listing's array is no object.
    Element,
    /// A link object lacks this member or holds it in another type.
    Member(&'static str),
    /// Two link objects carry this interface index.
    Twice(u32),
    /// No link object carries this interface index.
    Absent(u32),
    /// The device at the interface index `by` holds the word `if<index>`
    /// as its name or among its alternative names.
    Held { index: u32, by: u32 },
    /// An address listing holds another count of objects than one, or its
    /// object under another name than the device it was asked for.
    Device,
    /// An address of `addr_info` stands outside its row of the form; the
    /// word is the detail a capture refuses it under.
    Address(&'static str),
    /// An entry of a neighbor listing stands outside its row of the form:
    /// the word is the member that does, and `element` for an entry that
    /// is no object.
    Neighbor(&'static str),
    /// A route of a route listing stands outside its row of the form: the
    /// word is the member that does, `element` for a route that is no
    /// object, and `dev` as well for a device's name that no link of the
    /// same process's link listing carries, or more than one.
    Route(&'static str),
    /// A route of a route listing holds no member `table`, as each route
    /// of a listing of one table does. It is judged ahead of the route's
    /// other members.
    NoTable,
    /// A rule of a rule listing stands outside its row of the form: the
    /// word is the member that does, and `element` for a rule that is no
    /// object.
    Rule(&'static str),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VersionLine => f.write_str(
                "`ip -V` printed another text than `ip utility, iproute2-X.Y.Z`, alone or with \
                 `, libbpf ` and one, two or three numbers",
            ),
            Self::Below(Version(major, minor, patch)) => {
                let Version(x, y, z) = FLOOR;
                write!(
                    f,
                    "the host's `ip` is iproute2 {major}.{minor}.{patch}, below {x}.{y}.{z}"
                )
            }
            Self::Form { at, what } => {
                write!(f, "the listing holds {what} at byte {at}")
            }
            Self::Element => f.write_str("an element of the listing's array is no object"),
            Self::Member(name) => write!(
                f,
                "a link of the listing lacks `{name}` or holds it in another type"
            ),
            Self::Twice(index) => {
                write!(
                    f,
                    "two links of the listing carry the interface index {index}"
                )
            }
            Self::Absent(index) => {
                write!(
                    f,
                    "no link of the listing carries the interface index {index}"
                )
            }
            Self::Held { index, by } => write!(
                f,
                "the link at the interface index {by} holds the word if{index}"
            ),
            Self::Device => f.write_str(
                "the address listing holds another count of devices than one, or a device of \
                 another name than the one asked for",
            ),
            Self::Address(word) => write!(
                f,
                "an address of the listing stands outside its row: `{word}`"
            ),
            Self::Neighbor(member) => write!(
                f,
                "an entry of the neighbor listing stands outside its row: `{member}`"
            ),
            Self::Route(member) => write!(
                f,
                "a route of the listing stands outside its row: `{member}`"
            ),
            Self::NoTable => f.write_str("a route of the listing holds no member `table`"),
            Self::Rule(member) => write!(
                f,
                "a rule of the listing stands outside its row: `{member}`"
            ),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<Refusal> for io::Error {
    /// `NotFound` where the listing shows two devices at one index, none at
    /// the release's, or another device that holds the index's word, and
    /// `InvalidData` for a text outside the form.
    fn from(refusal: Refusal) -> Self {
        let kind = match refusal {
            Refusal::Twice(_) | Refusal::Absent(_) | Refusal::Held { .. } => {
                io::ErrorKind::NotFound
            }
            Refusal::VersionLine
            | Refusal::Below(_)
            | Refusal::Form { .. }
            | Refusal::Element
            | Refusal::Member(_)
            | Refusal::Device
            | Refusal::Address(_)
            | Refusal::Neighbor(_)
            | Refusal::Route(_)
            | Refusal::NoTable
            | Refusal::Rule(_) => io::ErrorKind::InvalidData,
        };
        io::Error::new(kind, refusal)
    }
}

/// The three numbers of `text`, `X.Y.Z`, each with no sign and no leading
/// zero and inside 32 bits.
fn three(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.').map(str::as_bytes);
    let numbers = [
        canonical_number(parts.next()?)?,
        canonical_number(parts.next()?)?,
        canonical_number(parts.next()?)?,
    ];
    parts.next().is_none().then_some(numbers)
}

/// Whether `text` is one, two or three numbers divided by dots, each with
/// no sign and no leading zero and inside 32 bits: the libbpf version of
/// a version line. The tool prints there what stands behind `libbpf.so.`
/// in the name of the library file it has mapped, the library's whole
/// version or, where a host lays the library under its soname alone, one
/// number. The part decides nothing of the floor, so its form is held and
/// its numbers are not read.
fn library_version(text: &str) -> bool {
    let mut numbers = 0;
    text.split('.').all(|number| {
        numbers += 1;
        numbers <= 3 && canonical_number::<u32>(number.as_bytes()).is_some()
    })
}

/// The version `output` names, what `ip -V` printed, where it is at or
/// above [`FLOOR`].
///
/// # Errors
///
/// [`Refusal::VersionLine`] for a text outside the line's one form, and
/// [`Refusal::Below`] for a version below the floor.
pub(crate) fn admitted(output: &str) -> Result<Version, Refusal> {
    let line = output.strip_suffix('\n').ok_or(Refusal::VersionLine)?;
    let named = line
        .strip_prefix("ip utility, iproute2-")
        .ok_or(Refusal::VersionLine)?;
    let (version, libbpf) = match named.split_once(", libbpf ") {
        Some((version, libbpf)) => (version, Some(libbpf)),
        None => (named, None),
    };
    if libbpf.is_some_and(|libbpf| !library_version(libbpf)) {
        return Err(Refusal::VersionLine);
    }
    let [major, minor, patch] = three(version).ok_or(Refusal::VersionLine)?;
    let version = Version(major, minor, patch);
    if version < FLOOR {
        return Err(Refusal::Below(version));
    }
    Ok(version)
}

/// A value of the closed form. The derived order, by the variants as they
/// stand here and then by what each holds, lets a settled listing run keep
/// the elements of its runs in a set.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    /// An unsigned whole number that fits 64 bits.
    Number(u64),
    /// A number of another form: with a sign, a fraction or an exponent,
    /// or past 64 bits. The two lifetimes of an address take one, and no
    /// other member the binder reads does.
    OtherNumber,
    String(String),
    Array(Vec<Value>),
    /// The members in printed order; no name stands twice.
    Object(Vec<(String, Value)>),
}

/// A listing's output and the place the check has reached in it.
struct Text<'t> {
    bytes: &'t [u8],
    at: usize,
}

impl Text<'_> {
    fn refuse(&self, what: &'static str) -> Refusal {
        Refusal::Form { at: self.at, what }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    /// Passes `byte` where it stands next.
    fn take(&mut self, byte: u8) -> bool {
        let stands = self.peek() == Some(byte);
        self.at += usize::from(stands);
        stands
    }

    /// The value that stands next, inside `depth` containers. A container
    /// that would be one past [`DEPTH`] is refused at its opening byte, so
    /// the calls nest no deeper than the bound.
    fn value(&mut self, depth: usize) -> Result<Value, Refusal> {
        match self.peek() {
            Some(b'[' | b'{') if depth == DEPTH => {
                Err(self.refuse("a container nested deeper than the bound"))
            }
            Some(b'[') => self.array(depth + 1).map(Value::Array),
            Some(b'{') => self.object(depth + 1).map(Value::Object),
            Some(b'"') => self.string().map(Value::String),
            Some(b'0'..=b'9' | b'-') => self.number(),
            _ => self.word(),
        }
    }

    /// One of the three words of the form.
    fn word(&mut self) -> Result<Value, Refusal> {
        let rest = &self.bytes[self.at..];
        let words = [
            ("true", Value::Bool(true)),
            ("false", Value::Bool(false)),
            ("null", Value::Null),
        ];
        for (word, value) in words {
            if rest.starts_with(word.as_bytes()) {
                self.at += word.len();
                return Ok(value);
            }
        }
        Err(self.refuse("a text that opens no value of the form"))
    }

    /// The array that opens here, as container number `depth`.
    fn array(&mut self, depth: usize) -> Result<Vec<Value>, Refusal> {
        self.at += 1;
        let mut elements = Vec::new();
        if self.take(b']') {
            return Ok(elements);
        }
        loop {
            elements.push(self.value(depth)?);
            if self.take(b']') {
                return Ok(elements);
            }
            if !self.take(b',') {
                return Err(self.refuse("an element with no comma and no close behind it"));
            }
        }
    }

    /// The object that opens here, as container number `depth`.
    fn object(&mut self, depth: usize) -> Result<Vec<(String, Value)>, Refusal> {
        self.at += 1;
        let mut members = Vec::new();
        if self.take(b'}') {
            return Ok(members);
        }
        loop {
            if self.peek() != Some(b'"') {
                return Err(self.refuse("a member with no name"));
            }
            let name = self.string()?;
            if !self.take(b':') {
                return Err(self.refuse("a member's name with no colon behind it"));
            }
            members.push((name, self.value(depth)?));
            if self.take(b'}') {
                break;
            }
            if !self.take(b',') {
                return Err(self.refuse("a member with no comma and no close behind it"));
            }
        }
        // One sort finds a name that stands twice, whatever the object's size.
        let mut names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
        names.sort_unstable();
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(self.refuse("the close of an object that holds a member name twice"));
        }
        Ok(members)
    }

    /// The string that opens here, with each escape read as the byte it
    /// stands for.
    fn string(&mut self) -> Result<String, Refusal> {
        self.at += 1;
        let mut text = Vec::new();
        loop {
            let Some(byte) = self.peek() else {
                return Err(self.refuse("the end of the output inside a string"));
            };
            match byte {
                b'"' => break,
                b'\\' => {
                    self.at += 1;
                    text.push(match self.peek() {
                        Some(b'"') => b'"',
                        Some(b'\\') => b'\\',
                        Some(b'b') => 0x08,
                        Some(b'f') => 0x0c,
                        Some(b'n') => b'\n',
                        Some(b'r') => b'\r',
                        Some(b't') => b'\t',
                        _ => return Err(self.refuse("an escape the tool does not print")),
                    });
                }
                0x00..=0x1f => return Err(self.refuse("a raw control byte in a string")),
                _ => text.push(byte),
            }
            self.at += 1;
        }
        self.at += 1;
        // The output is UTF-8 and only its ASCII bytes were dropped or replaced, by ASCII bytes, so
        // the bytes kept are UTF-8 as well; the check answers a refusal where they are not.
        String::from_utf8(text).map_err(|_| self.refuse("the close of a string that is no UTF-8"))
    }

    /// The number that opens here with a digit or a minus, in JSON's form:
    /// digits with no leading zero, then a fraction and an exponent where
    /// they stand. [`Value::Number`] for an unsigned whole number that
    /// fits 64 bits, and [`Value::OtherNumber`] for every other one.
    fn number(&mut self) -> Result<Value, Refusal> {
        let start = self.at;
        let signed = self.take(b'-');
        let whole = self.digits();
        if whole == 0 {
            return Err(self.refuse("a minus with no digit behind it"));
        }
        if whole > 1 && self.bytes[self.at - whole] == b'0' {
            return Err(self.refuse("the end of a number with a leading zero"));
        }
        let mut plain = !signed;
        if self.take(b'.') {
            plain = false;
            if self.digits() == 0 {
                return Err(self.refuse("a fraction with no digit"));
            }
        }
        if self.take(b'e') || self.take(b'E') {
            plain = false;
            let _sign = self.take(b'-') || self.take(b'+');
            if self.digits() == 0 {
                return Err(self.refuse("an exponent with no digit"));
            }
        }
        let unsigned = plain
            .then(|| canonical_number(&self.bytes[start..self.at]))
            .flatten();
        Ok(unsigned.map_or(Value::OtherNumber, Value::Number))
    }

    /// Passes the decimal digits that stand next and returns their count.
    fn digits(&mut self) -> usize {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - start
    }
}

/// The arrays of `output`, what one `ip -json` process printed for the `N`
/// commands it was fed: one array for each command, in order, each closed
/// by one newline.
///
/// # Errors
///
/// [`Refusal::Form`] for an output outside the closed form, with the byte
/// at which it leaves the form.
pub(crate) fn arrays<const N: usize>(output: &str) -> Result<[Vec<Value>; N], Refusal> {
    let mut arrays: [Vec<Value>; N] = std::array::from_fn(|_| Vec::new());
    read_arrays(output, &mut arrays)?;
    Ok(arrays)
}

/// The arrays of `output` as [`arrays`] reads them, for a count of
/// commands that only the run knows: a settled listing run takes it from
/// the commands it fed its program.
///
/// # Errors
///
/// As [`arrays`].
pub(crate) fn arrays_of(output: &str, commands: usize) -> Result<Vec<Vec<Value>>, Refusal> {
    let mut arrays = vec![Vec::new(); commands];
    read_arrays(output, &mut arrays)?;
    Ok(arrays)
}

/// Reads `output` as one array for each place of `arrays`, in order, each
/// closed by one newline, with nothing behind the last.
fn read_arrays(output: &str, arrays: &mut [Vec<Value>]) -> Result<(), Refusal> {
    let mut text = Text {
        bytes: output.as_bytes(),
        at: 0,
    };
    for array in arrays {
        if text.peek() != Some(b'[') {
            return Err(text.refuse("no array where a command's array opens"));
        }
        *array = text.array(1)?;
        if !text.take(b'\n') {
            return Err(text.refuse("text behind an array's close"));
        }
    }
    if text.at != output.len() {
        return Err(text.refuse("text behind the last command's array"));
    }
    Ok(())
}

/// The member `name` of an object's `members`.
fn member<'v>(members: &'v [(String, Value)], name: &str) -> Option<&'v Value> {
    (members.iter())
        .find(|(held, _)| held == name)
        .map(|(_, value)| value)
}

/// The string member `name` of an object's `members`.
fn string<'v>(members: &'v [(String, Value)], name: &'static str) -> Result<&'v str, Refusal> {
    match member(members, name) {
        Some(Value::String(text)) => Ok(text),
        _ => Err(Refusal::Member(name)),
    }
}

/// The strings of the array member `name` of an object's `members`, and
/// `None` for an object that holds no such member.
///
/// # Errors
///
/// `Err` where the member is no array or holds an element that is no
/// string.
fn strings<'v>(members: &'v [(String, Value)], name: &str) -> Result<Option<Vec<&'v str>>, ()> {
    let elements = match member(members, name) {
        None => return Ok(None),
        Some(Value::Array(elements)) => elements,
        Some(_) => return Err(()),
    };
    let strings = elements.iter().map(|element| match element {
        Value::String(text) => Ok(text.as_str()),
        _ => Err(()),
    });
    strings.collect::<Result<_, _>>().map(Some)
}

/// The string member `name` of an object's `members`, and `None` for an
/// object that holds no such member.
///
/// # Errors
///
/// `Err` where the member is no string.
fn text<'v>(members: &'v [(String, Value)], name: &str) -> Result<Option<&'v str>, ()> {
    match member(members, name) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(()),
    }
}

/// One device of a link listing or of an address listing: the members the
/// binder decides from.
#[derive(Debug)]
pub(crate) struct Link<'v> {
    pub(crate) index: u32,
    pub(crate) name: &'v str,
    pub(crate) altnames: Vec<&'v str>,
    /// Every member of the device's object, the unread ones among them.
    members: &'v [(String, Value)],
}

impl<'v> Link<'v> {
    /// The device `object` describes, an element of a link listing or of
    /// an address listing.
    fn read(object: &'v Value) -> Result<Self, Refusal> {
        let Value::Object(members) = object else {
            return Err(Refusal::Element);
        };
        let index = match member(members, "ifindex") {
            Some(Value::Number(index)) => u32::try_from(*index).ok(),
            _ => None,
        };
        let altnames = strings(members, "altnames").map_err(|()| Refusal::Member("altnames"))?;
        Ok(Self {
            index: index.ok_or(Refusal::Member("ifindex"))?,
            name: string(members, "ifname")?,
            altnames: altnames.unwrap_or_default(),
            members,
        })
    }

    /// Whether the device holds `word` as its name or among its
    /// alternative names, each compared whole.
    pub(crate) fn holds(&self, word: &str) -> bool {
        self.name == word || self.altnames.contains(&word)
    }

    /// Whether the device is an Ethernet device whose hardware address is
    /// `mac`: its `link_type` reads `ether` and its `address` spells `mac`.
    ///
    /// # Errors
    ///
    /// [`Refusal::Member`] where one of the two is absent or no string.
    pub(crate) fn holds_mac(&self, mac: [u8; 6]) -> Result<bool, Refusal> {
        let kind = string(self.members, "link_type")?;
        let address = string(self.members, "address")?;
        Ok(kind == "ether" && parse_mac(address) == Some(mac))
    }
}

/// The devices of `listing`, the array of a link listing: what
/// `ip -json link show` printed at a restore, and what the `link show` of
/// a capture's IPv6 program and of its program of the links and the IPv4
/// rules printed.
///
/// # Errors
///
/// [`Refusal::Element`] and [`Refusal::Member`] for a link object outside
/// its row of the form, and
/// [`Refusal::Twice`] where two objects carry one interface index.
pub(crate) fn links(listing: &[Value]) -> Result<Vec<Link<'_>>, Refusal> {
    let links: Vec<Link<'_>> = (listing.iter()).map(Link::read).collect::<Result<_, _>>()?;
    let mut indexes: Vec<u32> = links.iter().map(|link| link.index).collect();
    indexes.sort_unstable();
    match indexes.windows(2).find(|pair| pair[0] == pair[1]) {
        Some(pair) => Err(Refusal::Twice(pair[0])),
        None => Ok(links),
    }
}

/// The one device of `links` at the interface index `index`, which `ip`
/// reads the word `if<index>` as: `ip` reads a device word as a name or an
/// alternative name ahead of reading it as an index, so the word names
/// that device only where no other device holds it.
///
/// # Errors
///
/// [`Refusal::Held`] where another device holds the word as its name or
/// among its alternative names, and [`Refusal::Absent`] where no device
/// stands at the index.
pub(crate) fn device_at<'l, 'v>(
    links: &'l [Link<'v>],
    index: u32,
) -> Result<&'l Link<'v>, Refusal> {
    let word = format!("if{index}");
    let holder = (links.iter()).find(|link| link.index != index && link.holds(&word));
    if let Some(holder) = holder {
        return Err(Refusal::Held {
            index,
            by: holder.index,
        });
    }
    (links.iter())
        .find(|link| link.index == index)
        .ok_or(Refusal::Absent(index))
}

/// The name of `own`, a device of `links`, where it tells a route of the
/// device from another's. `ip` names a route's device by the device's
/// name, so the name tells nothing where another device of the listing
/// carries it as well, as a listing across a rename can show: `None` then.
pub(crate) fn sole_name<'v>(links: &[Link<'v>], own: &Link<'v>) -> Option<&'v str> {
    let mut others = links.iter().filter(|link| link.index != own.index);
    (!others.any(|link| link.name == own.name)).then_some(own.name)
}

/// What a capture takes from a device's address listing.
pub(crate) struct Addressed {
    /// The device's interface index, which the kernel keeps for a device
    /// across its renames.
    pub(crate) index: u32,
    /// The device's alternative names.
    pub(crate) altnames: Vec<String>,
    /// Each IPv4 address of the device as a capture records it, in listed
    /// order: `<local>/<prefixlen>`, then ` brd <broadcast>`,
    /// ` metric <metric>` and ` noprefixroute` where the address has them.
    pub(crate) addresses: Vec<String>,
    /// The local address of each `inet6` object of the listing, in listed
    /// order, whatever state the object gives it.
    pub(crate) addresses6: Vec<Ipv6Addr>,
}

/// The device `device` of `listing`, the array
/// `ip -json -details -N addr show dev <device>` printed: its interface
/// index, its alternative
/// names, its IPv4 addresses and the local address of each of its IPv6
/// addresses.
///
/// # Errors
///
/// [`Refusal::Device`] where the array holds another count of objects than
/// one or the object is of another name; [`Refusal::Element`] and
/// [`Refusal::Member`] for an object outside the link row, and
/// `Member("addr_info")` where that member is absent or no array;
/// [`Refusal::Address`] for an address outside its row.
pub(crate) fn addressed(listing: &[Value], device: &str) -> Result<Addressed, Refusal> {
    let [object] = listing else {
        return Err(Refusal::Device);
    };
    let link = Link::read(object)?;
    if link.name != device {
        return Err(Refusal::Device);
    }
    let Some(Value::Array(listed)) = member(link.members, "addr_info") else {
        return Err(Refusal::Member("addr_info"));
    };
    let (mut addresses, mut addresses6) = (Vec::new(), Vec::new());
    for object in listed {
        addresses6.extend(address6(object)?);
        addresses.extend(address(object, device)?);
    }
    let altnames = (link.altnames.iter())
        .map(|name| (*name).to_owned())
        .collect();
    Ok(Addressed {
        index: link.index,
        altnames,
        addresses,
        addresses6,
    })
}

/// The local address of `object`, an element of `addr_info`, where its
/// family is `inet6`; `None` for every other element, which [`address`]
/// judges. The tool prints each state of an address as a member that is
/// `true`: a member that is `true` under a name the row gives no type is
/// part of the row and changes nothing. A member the row names holds its
/// own type, and `true` in its place is outside the row.
///
/// # Errors
///
/// [`Refusal::Address`] with `addresses` for an `inet6` object outside its
/// row of the form.
fn address6(object: &Value) -> Result<Option<Ipv6Addr>, Refusal> {
    const OUTSIDE: Refusal = Refusal::Address("addresses");
    let Value::Object(members) = object else {
        return Ok(None);
    };
    if !matches!(member(members, "family"), Some(Value::String(family)) if family == "inet6") {
        return Ok(None);
    }
    let mut local = None;
    for (name, value) in members {
        match (name.as_str(), value) {
            ("family", _) => {}
            ("local", Value::String(address)) => {
                local = Some(address.parse::<Ipv6Addr>().map_err(|_| OUTSIDE)?);
            }
            ("prefixlen", Value::Number(length)) if *length <= 128 => {}
            ("scope" | "protocol", Value::String(_)) => {}
            ("metric", Value::Number(_)) => {}
            ("valid_life_time" | "preferred_life_time", Value::Number(_) | Value::OtherNumber) => {}
            // A member the arms above name is no state, whatever it holds.
            ("local" | "prefixlen" | "scope" | "protocol" | "metric", _) => return Err(OUTSIDE),
            ("valid_life_time" | "preferred_life_time", _) => return Err(OUTSIDE),
            (_, Value::Bool(true)) => {}
            _ => return Err(OUTSIDE),
        }
    }
    local.map(Some).ok_or(OUTSIDE)
}

/// The address `object` describes, an element of `addr_info` in the
/// listing of `device`, as a capture records it; `None` for an address of
/// the family `inet6`.
///
/// # Errors
///
/// [`Refusal::Address`], judged in this order: the family (`addresses`);
/// the label, which must be the device's name (`label`); the local
/// address, which must be an IPv4 address (`addresses`) outside
/// 127.0.0.0/8 (`scope`); each other member in listed order, where a scope
/// other than `0` (`scope`), a peer's `address` (`peer`), `deprecated`
/// (`deprecated`) and every member outside the row or of another type
/// (`addresses`) refuse at their place; then a missing scope (`scope`) and
/// a missing prefix length (`addresses`).
fn address(object: &Value, device: &str) -> Result<Option<String>, Refusal> {
    const OUTSIDE: Refusal = Refusal::Address("addresses");
    let Value::Object(members) = object else {
        return Err(OUTSIDE);
    };
    match member(members, "family") {
        Some(Value::String(family)) if family == "inet" => {}
        Some(Value::String(family)) if family == "inet6" => return Ok(None),
        _ => return Err(OUTSIDE),
    }
    if !matches!(member(members, "label"), Some(Value::String(label)) if label == device) {
        return Err(Refusal::Address("label"));
    }
    let Some(Value::String(local)) = member(members, "local") else {
        return Err(OUTSIDE);
    };
    let local: Ipv4Addr = local.parse().map_err(|_| OUTSIDE)?;
    if local.is_loopback() {
        return Err(Refusal::Address("scope"));
    }
    let (mut prefix, mut metric, mut broadcast) = (None, None, None);
    let (mut global, mut no_prefix_route) = (false, false);
    for (name, value) in members {
        match (name.as_str(), value) {
            ("family" | "label" | "local", _) => {}
            ("prefixlen", Value::Number(length)) if *length <= 32 => prefix = Some(*length),
            ("metric", Value::Number(value)) => {
                metric = Some(u32::try_from(*value).map_err(|_| OUTSIDE)?);
            }
            ("broadcast", Value::String(address)) => {
                broadcast = Some(address.parse::<Ipv4Addr>().map_err(|_| OUTSIDE)?);
            }
            ("scope", Value::String(scope)) if scope == "0" => global = true,
            ("scope", _) => return Err(Refusal::Address("scope")),
            ("noprefixroute", Value::Bool(true)) => no_prefix_route = true,
            ("secondary" | "dynamic", Value::Bool(true)) => {}
            ("valid_life_time" | "preferred_life_time", Value::Number(_) | Value::OtherNumber) => {}
            ("address", _) => return Err(Refusal::Address("peer")),
            ("deprecated", _) => return Err(Refusal::Address("deprecated")),
            _ => return Err(OUTSIDE),
        }
    }
    if !global {
        return Err(Refusal::Address("scope"));
    }
    let Some(prefix) = prefix else {
        return Err(OUTSIDE);
    };
    let mut address = format!("{local}/{prefix}");
    if let Some(broadcast) = broadcast {
        let _ = write!(address, " brd {broadcast}");
    }
    if let Some(metric) = metric {
        let _ = write!(address, " metric {metric}");
    }
    if no_prefix_route {
        address += " noprefixroute";
    }
    Ok(Some(address))
}

/// One entry of a neighbor listing: the members the binder decides from.
#[derive(Debug)]
pub(crate) struct Neighbor<'v> {
    /// The entry's address, the member `dst`.
    pub(crate) address: Ipv4Addr,
    /// The name of the entry's device, the member `dev`, which the tool
    /// prints for an entry that has one in a listing asked by no device
    /// and in its answer to a keyed lookup of a proxy entry.
    pub(crate) device: Option<&'v str>,
    /// The entry's hardware address as the tool prints it, the member
    /// `lladdr`, where the entry holds one.
    pub(crate) link_address: Option<&'v str>,
    /// The words of the member `state`, one for each state the tool names
    /// of the entry, and `None` for an entry with no such member: the tool
    /// prints none for an entry in the kernel's state zero.
    pub(crate) states: Option<Vec<&'v str>>,
    /// Whether the entry holds the member `proxy`, whatever it holds.
    pub(crate) proxy: bool,
}

impl<'v> Neighbor<'v> {
    /// The entry `object` describes, an element of a neighbor listing.
    fn read(object: &'v Value) -> Result<Self, Refusal> {
        let Value::Object(members) = object else {
            return Err(Refusal::Neighbor("element"));
        };
        // The string member `name`, where the entry holds it.
        let string = |name: &'static str| text(members, name).map_err(|()| Refusal::Neighbor(name));
        let address = string("dst")?.and_then(|address| address.parse().ok());
        let device = string("dev")?;
        string("protocol")?;
        Ok(Self {
            address: address.ok_or(Refusal::Neighbor("dst"))?,
            device,
            link_address: string("lladdr")?,
            states: strings(members, "state").map_err(|()| Refusal::Neighbor("state"))?,
            proxy: member(members, "proxy").is_some(),
        })
    }
}

/// The entries of `listing`, each in its row.
fn rows(listing: &[Value]) -> Result<Vec<Neighbor<'_>>, Refusal> {
    listing.iter().map(Neighbor::read).collect()
}

/// Whether two of `keys` are equal. The kernel holds one entry for an
/// address of a device, so a pair in one array shows a dump that changed
/// while the tool read it, and no order of its entries is the table's.
fn twice<K: Ord>(mut keys: Vec<K>) -> bool {
    keys.sort_unstable();
    keys.windows(2).any(|pair| pair[0] == pair[1])
}

/// The entries of `listing`, the array `ip -4 -json -N` printed for a
/// `neigh show` asked by the device name `device`, in listed order.
///
/// # Errors
///
/// [`Refusal::Neighbor`] for an entry outside its row of the form, for one
/// that names another device than `device`, and for an address that two
/// entries of the array hold.
pub(crate) fn neighbors<'v>(
    listing: &'v [Value],
    device: &str,
) -> Result<Vec<Neighbor<'v>>, Refusal> {
    let entries = rows(listing)?;
    // The tool prints an entry's device only in a listing asked by no device, so an entry that
    // names another device stands in another listing than the one asked for.
    let foreign = |entry: &Neighbor<'_>| entry.device.is_some_and(|named| named != device);
    if entries.iter().any(foreign) {
        return Err(Refusal::Neighbor("dev"));
    }
    match twice(entries.iter().map(|entry| entry.address).collect()) {
        true => Err(Refusal::Neighbor("dst")),
        false => Ok(entries),
    }
}

/// The entries of `listing`, an array `ip -4 -json -N` printed for proxy
/// entries, in listed order: that of a `neigh show proxy` asked by no
/// device, every proxy entry of the network namespace, or that of one
/// `neigh get proxy` of a neighbor read's lookups, the entry the kernel
/// found, which the read holds to its count, its address and its device.
/// An entry of no device, which a lookup for any device matches, holds no
/// [`device`](Neighbor::device). The tool prints the member `proxy` on
/// each entry of either, so an entry without it shows an output
/// that is not the one asked for.
///
/// # Errors
///
/// [`Refusal::Neighbor`] for an entry outside its row of the form, for one
/// without the member `proxy`, and for an address that two entries of one
/// device, or two of none, hold.
pub(crate) fn proxies(listing: &[Value]) -> Result<Vec<Neighbor<'_>>, Refusal> {
    let entries = rows(listing)?;
    if !entries.iter().all(|entry| entry.proxy) {
        return Err(Refusal::Neighbor("proxy"));
    }
    let keys = entries.iter().map(|entry| (entry.address, entry.device));
    match twice(keys.collect()) {
        true => Err(Refusal::Neighbor("dst")),
        false => Ok(entries),
    }
}

/// The number of the main table, as `-N` prints it in the member `table`.
pub(crate) const MAIN: u32 = 254;

/// The members of an encapsulation's object that name a program: those
/// of a `bpf` encapsulation and that of the `seg6local` action
/// `End.BPF`. The tool prints the program's annotation as the member's
/// string.
const PROGRAMS: [&str; 4] = ["in", "out", "xmit", "endpoint"];

/// One route of a route listing: the members the binder decides from.
#[derive(Debug)]
pub(crate) struct Route<'v> {
    /// The number of the route's type, the member `type`: 1 for a unicast
    /// route, 2 for a local one and 5 for a multicast one.
    pub(crate) kind: u32,
    /// The member `dst`: `default`, an address with its prefix length, or
    /// an address alone for a host route.
    pub(crate) destination: &'v str,
    /// The numbers of the members `table`, `protocol` and `scope`.
    pub(crate) table: u32,
    pub(crate) protocol: u32,
    pub(crate) scope: u32,
    /// The interface index of the route's device: that of the one link
    /// whose name the member `dev` holds. `None` for a route with no such
    /// member.
    pub(crate) device: Option<u32>,
    /// The interface index of each next hop's device, in listed order;
    /// empty for a route with no member `nexthops`.
    pub(crate) hops: Vec<u32>,
    /// The member `metric`, where the route holds one.
    pub(crate) metric: Option<u32>,
    /// The words of the member `flags`; none for a route without it.
    pub(crate) flags: Vec<&'v str>,
    /// The member `gateway`, a gateway of the route's own family.
    pub(crate) gateway: Option<&'v str>,
    /// The members `family` and `host` of the member `via`, a gateway of
    /// another family than the route's.
    pub(crate) via: Option<(&'v str, &'v str)>,
    /// The member `prefsrc`, the route's preferred source address.
    pub(crate) source: Option<&'v str>,
    /// The member `tos`, the route's type of service, which `-N` prints
    /// as `0x` and two hexadecimal digits.
    pub(crate) tos: Option<&'v str>,
    /// The members `from`, where the object holds it, and `to` of the
    /// member `flow`, the route's realms, each a number in a string under
    /// `-N`.
    pub(crate) realms: Option<(Option<&'v str>, &'v str)>,
    /// Whether the route holds the member `nhid`, the id of a nexthop
    /// object.
    pub(crate) object: bool,
    /// Whether the route holds the member `encap`. An encapsulation of a
    /// next hop stands in that hop's object and is none of the route's.
    pub(crate) encapsulated: bool,
    /// Whether the route's encapsulation, or a next hop's, names a
    /// program: its object holds a member of [`PROGRAMS`]. The tool
    /// prints a program's annotation as that member's one string.
    pub(crate) annotated: bool,
    /// The members of the one object of the member `metrics`, in listed
    /// order: each metric under its name with its value. The tool prints
    /// no member for a metric's lock.
    pub(crate) metrics: Option<&'v [(String, Value)]>,
    /// Every member of the route's object, the unread ones among them.
    members: &'v [(String, Value)],
}

impl<'v> Route<'v> {
    /// The route `object` describes, an element of a route listing whose
    /// process listed `links` ahead of it.
    fn read(object: &'v Value, links: &[Link<'_>]) -> Result<Self, Refusal> {
        let Value::Object(members) = object else {
            return Err(Refusal::Route("element"));
        };
        // A listing of one table prints `table` on none of its routes, and the absent member is
        // what shows such a listing, whatever else the route holds: it is judged first.
        if member(members, "table").is_none() {
            return Err(Refusal::NoTable);
        }
        let string = |members: &'v [(String, Value)], name: &'static str| {
            text(members, name).map_err(|()| Refusal::Route(name))
        };
        // A member that holds a number as its decimal digits in a string.
        let number = |name: &'static str| {
            string(members, name)?
                .and_then(|digits| canonical_number::<u32>(digits.as_bytes()))
                .ok_or(Refusal::Route(name))
        };
        // The tool prints an encapsulation as an object from 6.3.0 on. At 6.2.0 it prints a
        // string, and the encapsulation's own members stand beside the route's. The answer is
        // whether the object names a program.
        let encapsulated = |members: &'v [(String, Value)]| match member(members, "encap") {
            None => Ok(false),
            Some(Value::Object(block)) => {
                Ok(PROGRAMS.iter().any(|name| member(block, name).is_some()))
            }
            Some(_) => Err(Refusal::Route("encap")),
        };
        // The interface index of the one link named `name`.
        let index = |name: &str| {
            let mut named = links.iter().filter(|link| link.name == name);
            match (named.next(), named.next()) {
                (Some(link), None) => Ok(link.index),
                _ => Err(Refusal::Route("dev")),
            }
        };
        let mut annotated = encapsulated(members)?;
        let hops = match member(members, "nexthops") {
            None => Vec::new(),
            Some(Value::Array(hops)) => (hops.iter())
                .map(|hop| {
                    let Value::Object(hop) = hop else {
                        return Err(Refusal::Route("nexthops"));
                    };
                    annotated |= encapsulated(hop)?;
                    index(string(hop, "dev")?.ok_or(Refusal::Route("dev"))?)
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(Refusal::Route("nexthops")),
        };
        let metric = match member(members, "metric") {
            None => None,
            Some(Value::Number(metric)) => {
                Some(u32::try_from(*metric).map_err(|_| Refusal::Route("metric"))?)
            }
            Some(_) => return Err(Refusal::Route("metric")),
        };
        let flags = strings(members, "flags").map_err(|()| Refusal::Route("flags"))?;
        // A gateway of another family: the tool prints its family's name and its address.
        let via = match member(members, "via") {
            None => None,
            Some(Value::Object(via)) => {
                let family = string(via, "family")?.ok_or(Refusal::Route("via"))?;
                Some((family, string(via, "host")?.ok_or(Refusal::Route("via"))?))
            }
            Some(_) => return Err(Refusal::Route("via")),
        };
        let realms = match member(members, "flow") {
            None => None,
            Some(Value::Object(flow)) => Some((
                string(flow, "from")?,
                string(flow, "to")?.ok_or(Refusal::Route("flow"))?,
            )),
            Some(_) => return Err(Refusal::Route("flow")),
        };
        let object = match member(members, "nhid") {
            None => false,
            Some(Value::Number(id)) if u32::try_from(*id).is_ok() => true,
            Some(_) => return Err(Refusal::Route("nhid")),
        };
        // The tool prints a route's metrics as the members of one object in an array.
        let metrics = match member(members, "metrics") {
            None => None,
            Some(Value::Array(metrics)) => match &metrics[..] {
                [Value::Object(metrics)] => Some(&metrics[..]),
                _ => return Err(Refusal::Route("metrics")),
            },
            Some(_) => return Err(Refusal::Route("metrics")),
        };
        Ok(Self {
            kind: number("type")?,
            destination: string(members, "dst")?.ok_or(Refusal::Route("dst"))?,
            table: number("table")?,
            protocol: number("protocol")?,
            scope: number("scope")?,
            device: string(members, "dev")?.map(index).transpose()?,
            hops,
            metric,
            flags: flags.unwrap_or_default(),
            gateway: string(members, "gateway")?,
            via,
            source: string(members, "prefsrc")?,
            tos: string(members, "tos")?,
            realms,
            object,
            encapsulated: member(members, "encap").is_some(),
            annotated,
            metrics,
            members,
        })
    }

    /// Whether each member of the route's object is one of `names`. The
    /// form refuses a member name twice in one object, so each of `names`
    /// stands once at the most.
    pub(crate) fn holds_only(&self, names: &[&str]) -> bool {
        (self.members.iter()).all(|(name, _)| names.contains(&name.as_str()))
    }

    /// Whether the members of the route's object are exactly `names`, in
    /// whatever order. The form refuses a member name twice in one object,
    /// so as many members as `names`, each of them one of `names`, are
    /// each name once.
    pub(crate) fn holds_exactly(&self, names: &[&str]) -> bool {
        self.members.len() == names.len()
            && (self.members.iter()).all(|(name, _)| names.contains(&name.as_str()))
    }

    /// Whether the route's member `name` is the string `text`.
    pub(crate) fn holds(&self, name: &str, text: &str) -> bool {
        matches!(member(self.members, name), Some(Value::String(held)) if held == text)
    }

    /// The route as [`words`] shows it.
    pub(crate) fn words(&self) -> String {
        words(self.members)
    }
}

/// The routes of `listing`, the array `ip -json -details -N` printed for a
/// `route show table all`, in listed order, where the same process listed
/// `links` ahead of it: the tool names a route's device by the name its
/// process first read for the device's index, which the link listing
/// ahead of the routes gives for each device that stood at that listing.
/// A destination may stand in several routes, by table, metric and type,
/// so the listing holds no route to one key.
///
/// # Errors
///
/// [`Refusal::NoTable`] for a route without its member `table`, which is
/// judged ahead of that route's other members; [`Refusal::Route`] with
/// the member's word for a route outside its row of the form, a `table`
/// that is no number in a string among them, and with `dev` for a
/// device's name that no link or more than one carries. The first route
/// in listed order that is refused gives the answer.
pub(crate) fn routes<'v>(
    listing: &'v [Value],
    links: &[Link<'_>],
) -> Result<Vec<Route<'v>>, Refusal> {
    (listing.iter())
        .map(|object| Route::read(object, links))
        .collect()
}

/// One rule of a rule listing: the members the binder decides from.
#[derive(Debug)]
pub(crate) struct Rule<'v> {
    /// The member `priority`, the rule's place among the rules of its
    /// family. Several rules can stand at one priority.
    pub(crate) priority: u32,
    /// The member `src`: `all`, `0` or an address.
    pub(crate) source: &'v str,
    /// The member `dst`, which a rule to every destination does not hold.
    pub(crate) destination: Option<&'v str>,
    /// The device names of the members `iif` and `oif`, each as the kernel
    /// holds it for the rule.
    pub(crate) incoming: Option<&'v str>,
    pub(crate) outgoing: Option<&'v str>,
    /// Whether the rule holds the member `iif_detached`, and whether it
    /// holds `oif_detached`: the kernel's mark that the rule is attached
    /// to no device by that name, which the tool prints behind the name.
    /// A rule with the mark selects no device by that name. The mark says
    /// nothing of which device a rule without it is attached to: the
    /// kernel holds that as an index, and the name can stand on another
    /// device by now.
    pub(crate) incoming_detached: bool,
    pub(crate) outgoing_detached: bool,
    /// Whether the rule holds the member `not`, which inverts its
    /// selectors.
    pub(crate) inverted: bool,
    /// The members `srclen` and `dstlen`, the prefix length of `src` and
    /// of `dst`, which the tool prints for an address that is no host
    /// address.
    pub(crate) source_length: Option<u32>,
    pub(crate) destination_length: Option<u32>,
    /// The number of the member `table`, the table the rule looks up;
    /// `None` for a rule that holds none.
    pub(crate) table: Option<u32>,
    /// Every member of the rule's object, the unread ones among them.
    members: &'v [(String, Value)],
}

impl<'v> Rule<'v> {
    /// The rule `object` describes, an element of a rule listing.
    fn read(object: &'v Value) -> Result<Self, Refusal> {
        let Value::Object(members) = object else {
            return Err(Refusal::Rule("element"));
        };
        let string = |name: &'static str| text(members, name).map_err(|()| Refusal::Rule(name));
        let priority = match member(members, "priority") {
            Some(Value::Number(priority)) => u32::try_from(*priority).ok(),
            _ => None,
        };
        let priority = priority.ok_or(Refusal::Rule("priority"))?;
        // A rule that looks no table up holds no `table`, and one that does holds the table's
        // number.
        let table = match string("table")? {
            None => None,
            Some(digits) => {
                Some(canonical_number::<u32>(digits.as_bytes()).ok_or(Refusal::Rule("table"))?)
            }
        };
        // A member the tool prints with `null` where the rule holds the mark: the kernel's mark
        // of a detached name, and `not`.
        let marked = |name: &'static str| match member(members, name) {
            None => Ok(false),
            Some(Value::Null | Value::Bool(true)) => Ok(true),
            Some(_) => Err(Refusal::Rule(name)),
        };
        let length = |name: &'static str| match member(members, name) {
            None => Ok(None),
            Some(Value::Number(length)) => {
                (u32::try_from(*length).map(Some)).map_err(|_| Refusal::Rule(name))
            }
            Some(_) => Err(Refusal::Rule(name)),
        };
        Ok(Self {
            priority,
            source: string("src")?.ok_or(Refusal::Rule("src"))?,
            destination: string("dst")?,
            incoming: string("iif")?,
            outgoing: string("oif")?,
            incoming_detached: marked("iif_detached")?,
            outgoing_detached: marked("oif_detached")?,
            inverted: marked("not")?,
            source_length: length("srclen")?,
            destination_length: length("dstlen")?,
            table,
            members,
        })
    }

    /// Whether each member of the rule's object is one of `names`.
    pub(crate) fn holds_only(&self, names: &[&str]) -> bool {
        (self.members.iter()).all(|(name, _)| names.contains(&name.as_str()))
    }

    /// Whether the rule's object holds a member `name`.
    pub(crate) fn holds(&self, name: &str) -> bool {
        member(self.members, name).is_some()
    }

    /// The rule as [`words`] shows it.
    pub(crate) fn words(&self) -> String {
        words(self.members)
    }
}

/// The rules of `listing`, the array `ip -json -details -N` printed for a
/// `rule show`, in listed order.
///
/// # Errors
///
/// [`Refusal::Rule`] with the member's word for a rule outside its row of
/// the form.
pub(crate) fn rules(listing: &[Value]) -> Result<Vec<Rule<'_>>, Refusal> {
    listing.iter().map(Rule::read).collect()
}

/// The members of an object as a line of words, in listed order: each
/// member's name and then its value, a string and a number as they
/// stand, the elements of an array and the members of an object in their
/// order. A member that holds `null`, or a number the form reads no value
/// of, shows by its name alone, and one that holds an empty array or
/// object is left out.
fn words(members: &[(String, Value)]) -> String {
    fn said(held: &Value, line: &mut Vec<String>) {
        match held {
            Value::Null | Value::OtherNumber => {}
            Value::Bool(flag) => line.push(flag.to_string()),
            Value::Number(number) => line.push(number.to_string()),
            Value::String(text) => line.push(text.clone()),
            Value::Array(elements) => elements.iter().for_each(|element| said(element, line)),
            Value::Object(members) => object(members, line),
        }
    }
    fn object(members: &[(String, Value)], line: &mut Vec<String>) {
        for (name, held) in members {
            let empty = matches!(held, Value::Array(elements) if elements.is_empty())
                || matches!(held, Value::Object(members) if members.is_empty());
            if !empty {
                line.push(name.clone());
                said(held, line);
            }
        }
    }
    let mut line = Vec::new();
    object(members, &mut line);
    line.join(" ")
}
