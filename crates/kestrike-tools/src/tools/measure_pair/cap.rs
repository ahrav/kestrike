//! The cap of the kind's two throughput rows: the most body bytes a second of the workload's mix
//! that the client class's sustained rate carries on the wire.
//!
//! The sustained rate is a count of bits a second on the wire, which a run's order gives the
//! command, so no file of the tool holds a rate. A datagram costs its own bytes and
//! [`LINK_BYTES`] of Ethernet, IPv4 and UDP headers. An object crosses the wire as its metadata
//! and its body in DATA datagrams of at most [`DATA_BYTES`] of payload each, behind a header of
//! [`HEADER_BYTES`]. A request of the mix is one object of each class by the class's weight, so
//! with `d` the DATA datagrams of a class, `ceil((body + metadata) / DATA_BYTES)`, the mix
//! costs toward the client, for a hit,
//! `sum(weight * (body + metadata + d * (HEADER_BYTES + LINK_BYTES)))` bytes, and from it, for a
//! fill, one datagram of a header more for each object: that sum plus
//! `sum(weight * (HEADER_BYTES + LINK_BYTES))`. The cap is the mix's body bytes over those wire
//! bytes, times the wire's bytes a second, the sustained rate over 8, rounded down:
//! `floor(rate * sum(weight * body) / (8 * wire))`.
//!
//! For the kind's four classes, bodies of 8,192, 15,743, 241,011 and 8,076 bytes with 48, 48,
//! 48 and 0 of metadata at one weight each, the mix holds 273,022 body bytes in 35 DATA
//! datagrams: a hit costs 273,166 + 35 * 234 = 281,356 bytes and a fill 282,292. At
//! 3,750,000,000 bits a second the caps are 454,865,233 bytes a second for hits and
//! 453,357,029 for fills.
//!
//! The cap is the raw wire's limit, one figure for the raw path and for a candidate alike: it
//! is a rule of the score at the workload file's mix and no figure of a run, and a throughput
//! line prints the lesser of its figure and the cap. The rule counts an object's DATA
//! datagrams and, for a fill, one request more. The START and the COMPLETE of a served GET,
//! and the BEGIN and the PREPARE of a served fill where they are more than that one request,
//! are the cache's own framing and are left out of the cap on purpose: that framing costs
//! bytes on the wire that the rule does not count; the cost belongs to the served path and is
//! no cap. A figure above the cap names no regime of the wire; the record's readings of the
//! client's port at the phase's two bounds state what the port counted.
//!
//! The rule multiplies the rate by the mix's body bytes ahead of its division, so [`caps`]
//! gives none where that product leaves 128 bits though the cap itself would stand in them;
//! `measure-pair lines` holds the sizes of a driven workload to a driver's plan, under which
//! the product stands, and hands the rule no such mix.

use crate::measure::workload::Workload;

/// The most bytes of an object in one DATA datagram.
const DATA_BYTES: u128 = 8192;

/// The bytes of a DATA datagram's header, ahead of its payload.
const HEADER_BYTES: u128 = 192;

/// The bytes of the Ethernet, IPv4 and UDP headers a datagram costs on the wire.
const LINK_BYTES: u128 = 42;

/// The caps of the two throughput rows, in body bytes a second, each rounded down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// The cap of `hit-throughput`: the mix's body bytes toward the client.
    pub hit: u128,
    /// The cap of `fill-throughput`: the mix's body bytes from the client.
    pub fill: u128,
}

/// The caps of `workload`'s mix at the sustained rate `bits_per_second`, as the module derives
/// them, and `None` where the rate times the mix's body bytes, `sum(weight * body)`, does not
/// stand in 128 bits. A workload file bounds a size by 64 bits and its weights' sum by 2^32,
/// so a mix can hold up to 2^96 body bytes, and beside such a mix a rate above 2^32 bits a
/// second leaves the range.
pub fn caps(workload: &Workload, bits_per_second: u64) -> Option<Caps> {
    let classes = workload.object_bytes().iter();
    let classes = classes
        .zip(workload.metadata_bytes())
        .zip(workload.weights());
    let (mut body, mut hit, mut objects) = (0u128, 0u128, 0u128);
    for ((&size, &metadata), &weight) in classes {
        let (weight, object) = (u128::from(weight), u128::from(size) + u128::from(metadata));
        let datagrams = object.div_ceil(DATA_BYTES);
        body += weight * u128::from(size);
        hit += weight * (object + datagrams * (HEADER_BYTES + LINK_BYTES));
        objects += weight;
    }
    let fill = hit + objects * (HEADER_BYTES + LINK_BYTES);
    let carried = u128::from(bits_per_second).checked_mul(body)?;
    Some(Caps {
        hit: carried.checked_div(8 * hit)?,
        fill: carried.checked_div(8 * fill)?,
    })
}

#[cfg(test)]
#[path = "cap_tests.rs"]
mod tests;
