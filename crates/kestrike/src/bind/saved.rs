//! The route dump `ip -4 route save table all` writes, read for the
//! metrics of a route as the kernel holds them: which are locked, and
//! the value of each.
//!
//! The JSON of a route listing holds a route's metrics without the lock:
//! the tool prints the word `lock` of a metric in its printed lines alone,
//! so `mtu lock 1400` and `mtu 1400` are one object there. The kernel's
//! own message of the route holds the lock as a mask, and `ip route save`
//! writes the messages of its listing as they came: four bytes of magic,
//! then each netlink message in its whole length. It runs as one command
//! of its process, so the listing is a strict one, as a capture's route
//! listing is. A capture asks for the dump only where a route of the
//! device holds the member `metrics`, and takes of it the lock of that
//! route. The dump is another process than the listing, so the capture
//! also holds the listing's value of each metric against the message's:
//! a lock is recorded only beside the value it stood with.
//!
//! The dump is read in two steps. [`lines`] holds the stream to its form
//! and gives its messages as text, one a line, which a settled listing
//! run compares as it compares printed lines. [`routes`] reads of each
//! line what names the route, the lock mask of its metrics and each
//! metric's payload.
//!
//! | Text | Taken | Refused |
//! |---|---|---|
//! | The stream | the magic `0x45311224` as the host orders its bytes, then messages one behind the other to the stream's end | another magic; a stream shorter than the magic |
//! | A message of the stream | a length of its own, in its first four bytes, that is a multiple of four, holds the header's sixteen bytes and ends inside the stream | every other length |
//! | A line | lowercase hexadecimal digits, two a byte, of one message, whose length is the line's bytes and whose type is that of a new route | every other line |
//! | A route's message | the header, the route's twelve bytes with the IPv4 family, and attributes one behind the other to the message's end, each with a length of its own that holds its four bytes and ends inside the message; `RTA_DST` of four bytes, `RTA_OIF`, `RTA_PRIORITY` and `RTA_TABLE` of four bytes each and `RTA_METRICS`, each once at the most; the attributes of `RTA_METRICS`, which stand in it by the same rule, each type once at the most, with `RTAX_LOCK` of four bytes; every other attribute unread | another family; an attribute that passes the message's end or is shorter than its own four bytes; one of the named attributes twice or of another length; two attributes of one type among the metrics |
//!
//! A message holds its numbers in the host's byte order and a
//! destination in the network's. [`lines`] writes a message's sequence
//! number and its port as zeros: the tool numbers a listing by its
//! process's clock and the kernel names the process's socket, so both
//! differ between two runs of one table, and a capture reads neither.

use std::fmt::Write as _;
use std::io;

/// The four bytes `ip route save` writes ahead of the first message.
const MAGIC: u32 = 0x4531_1224;
/// The bytes of a netlink message's header: its length, its type, its
/// flags, its sequence number and its port.
const HEADER: usize = 16;
/// The bytes of the header and of the route's own fields behind it, at
/// which a route's attributes begin.
const ATTRIBUTES: usize = HEADER + 12;
/// The type of a message that holds a route.
const NEW_ROUTE: u16 = 24;
const AF_INET: u8 = 2;
/// The attributes of a route the read takes, and the one attribute of
/// its metrics.
const RTA_DST: u16 = 1;
const RTA_OIF: u16 = 4;
const RTA_PRIORITY: u16 = 6;
const RTA_METRICS: u16 = 8;
const RTA_TABLE: u16 = 15;
const RTAX_LOCK: u16 = 1;
/// The bits of an attribute's type that hold the type: the two above them
/// are flags of the attribute's form.
const TYPE: u16 = 0x3fff;

/// One route of a dump: what names it, and its metrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Saved {
    /// The number of the route's type.
    pub(super) kind: u8,
    /// The destination's address and its prefix length; zero and zero for
    /// a default route.
    pub(super) destination: (u32, u8),
    /// The type of service.
    pub(super) tos: u8,
    pub(super) table: u32,
    /// The metric; zero for a route that holds none.
    pub(super) metric: u32,
    /// The interface index of the route's device, where the message names
    /// one.
    pub(super) device: Option<u32>,
    /// The mask of the locked metrics: the bit at a metric's own number
    /// is set where the metric is locked. Zero for a route with no lock.
    pub(super) locks: u32,
    /// Each metric the message holds, as its number and its payload as
    /// it stands, in the message's order. The kernel writes four bytes of
    /// a number in the host's byte order for every metric but the
    /// congestion control, whose payload is its name; the read holds no
    /// payload to that. The lock mask is none of them.
    pub(super) metrics: Vec<(u16, Vec<u8>)>,
}

fn refused(what: &str) -> io::Error {
    let said = format!("the route dump is outside its form: {what}");
    io::Error::new(io::ErrorKind::InvalidData, said)
}

/// The four bytes of `bytes` at `at` as a number in the host's byte
/// order.
fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_ne_bytes(four.try_into().ok()?))
}

/// The messages of `dump`, the bytes `ip route save` wrote, as text: one
/// line for each message, its bytes as lowercase hexadecimal digits with
/// the sequence number and the port as zeros.
///
/// # Errors
///
/// `InvalidData` for a stream outside the first two rows of the module's
/// table.
pub(super) fn lines(dump: &[u8]) -> io::Result<String> {
    let mut rest = (dump.strip_prefix(&MAGIC.to_ne_bytes())).ok_or_else(|| refused("its magic"))?;
    let mut lines = String::new();
    while !rest.is_empty() {
        let length = number(rest, 0).and_then(|length| usize::try_from(length).ok());
        let length = length.filter(|length| *length >= HEADER && length % 4 == 0);
        let message = length.and_then(|length| rest.get(..length));
        let message = message.ok_or_else(|| refused("a message's length"))?;
        for (at, byte) in message.iter().enumerate() {
            let byte = if (8..HEADER).contains(&at) { 0 } else { *byte };
            let _ = write!(lines, "{byte:02x}");
        }
        lines.push('\n');
        rest = &rest[message.len()..];
    }
    Ok(lines)
}

/// The attributes of `bytes`, each as its type and its payload, in their
/// order; `None` where one is shorter than its own four bytes or passes
/// the end of `bytes`. An attribute begins at the next multiple of four
/// behind the one ahead of it.
fn attributes(mut bytes: &[u8]) -> Option<Vec<(u16, &[u8])>> {
    let mut read = Vec::new();
    while !bytes.is_empty() {
        let length = usize::from(u16::from_ne_bytes(bytes.get(..2)?.try_into().ok()?));
        let kind = u16::from_ne_bytes(bytes.get(2..4)?.try_into().ok()?);
        read.push((kind & TYPE, bytes.get(4..length)?));
        bytes = bytes.get(length.next_multiple_of(4)..).unwrap_or(&[]);
    }
    Some(read)
}

/// The four bytes of the one attribute of type `kind` among `read`, in
/// the host's byte order; `Ok(None)` where none is of that type, and
/// `Err` for two of them and for one of another length.
fn sole(read: &[(u16, &[u8])], kind: u16) -> Result<Option<u32>, ()> {
    let mut of_kind = read.iter().filter(|(held, _)| *held == kind);
    match (of_kind.next(), of_kind.next()) {
        (None, _) => Ok(None),
        (Some((_, payload)), None) => {
            let four: [u8; 4] = (*payload).try_into().map_err(|_| ())?;
            Ok(Some(u32::from_ne_bytes(four)))
        }
        _ => Err(()),
    }
}

/// The routes of `lines`, the text [`lines`] gives for a dump, in their
/// order; `None` for a line or a message outside the last two rows of
/// the module's table.
pub(super) fn routes(lines: &str) -> Option<Vec<Saved>> {
    lines.lines().map(route).collect()
}

fn route(line: &str) -> Option<Saved> {
    let digit = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let pairs = line.as_bytes().chunks(2);
    let message: Vec<u8> = pairs
        .map(|pair| Some(digit(*pair.first()?)? << 4 | digit(*pair.get(1)?)?))
        .collect::<Option<_>>()?;
    let whole = usize::try_from(number(&message, 0)?).ok()? == message.len();
    let kind = u16::from_ne_bytes(message.get(4..6)?.try_into().ok()?);
    if !whole || kind != NEW_ROUTE {
        return None;
    }
    let [family, length, _, tos, table, _, _, kind, ..] = *message.get(HEADER..ATTRIBUTES)? else {
        return None;
    };
    if family != AF_INET {
        return None;
    }
    let read = attributes(message.get(ATTRIBUTES..)?)?;
    let metrics = read.iter().filter(|(held, _)| *held == RTA_METRICS);
    let metrics = match metrics.collect::<Vec<_>>()[..] {
        [] => Vec::new(),
        [(_, metrics)] => attributes(metrics)?,
        _ => return None,
    };
    let twice = |(place, (kind, _)): (usize, &(u16, &[u8]))| {
        metrics[..place].iter().any(|(held, _)| held == kind)
    };
    if metrics.iter().enumerate().any(twice) {
        return None;
    }
    let locks = sole(&metrics, RTAX_LOCK).ok()?.unwrap_or(0);
    // A destination stands in the network's byte order.
    let destination = sole(&read, RTA_DST).ok()?.map_or(0, u32::to_be);
    Some(Saved {
        kind,
        destination: (destination, length),
        tos,
        table: sole(&read, RTA_TABLE).ok()?.unwrap_or(u32::from(table)),
        metric: sole(&read, RTA_PRIORITY).ok()?.unwrap_or(0),
        device: sole(&read, RTA_OIF).ok()?,
        locks,
        metrics: (metrics.iter())
            .filter(|(kind, _)| *kind != RTAX_LOCK)
            .map(|(kind, payload)| (*kind, payload.to_vec()))
            .collect(),
    })
}
