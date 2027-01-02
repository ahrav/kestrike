//! The reader of the route dump (`saved`), over bytes worked by hand and
//! over the dump a build of the tool wrote.
//!
//! A message holds its numbers in the byte order of the host that wrote
//! it. The bytes here are those of a host that puts the low byte first,
//! as each host this binds on does, and the cases run on such a host
//! alone.

use super::saved::{self, Saved};

/// The bytes that `digits` spell, two hexadecimal digits a byte, with the
/// spaces that part a message's fields left out.
fn bytes(digits: &str) -> Vec<u8> {
    let digits: Vec<u8> = (digits.bytes())
        .filter(|digit| !digit.is_ascii_whitespace())
        .collect();
    digits
        .chunks(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).expect("premise: the digits are ASCII");
            u8::from_str_radix(pair, 16).expect("premise: two hexadecimal digits")
        })
        .collect()
}

/// The line `saved::lines` gives for the message `digits` spell: its
/// digits with no space between them.
fn line(digits: &str) -> String {
    digits.split_ascii_whitespace().collect()
}

/// The four bytes that open a dump, as a host that puts the low byte
/// first writes the magic `0x45311224`.
const MAGIC: &str = "24123145";

/// What iproute2 6.10.0 wrote for `ip -4 route save table all` on a host
/// whose one device holds one address, behind the magic, with the
/// fixture's addresses in the place of the host's: the eleven routes of
/// `fake_routes4::PRINTED` in their order, each one message. The device
/// stands at the interface index 2 and the loopback device at 1.
const WRITTEN: [&str; 11] = [
    "3c00000018002200dc83386b8c6d040002000000fc1000010000000008000f00102700000800060000020000080005000a0001010800040002000000",
    "3400000018002200dc83386b8c6d040002180000fc04fd010000000008000f0010270000080001000a0001000800040002000000",
    "4400000018002200dc83386b8c6d040002000000fe1000010000000008000f00fe0000000800060000020000080007000a000105080005000a0001010800040002000000",
    "4c00000018002200dc83386b8c6d040002200000fe1000010000000008000f00fe000000080001000a0000020800060000020000080007000a000105080005000a0001010800040002000000",
    "4400000018002200dc83386b8c6d040002180000fe02fd010000000008000f00fe000000080001000a0001000800060000020000080007000a0001050800040002000000",
    "4400000018002200dc83386b8c6d040002200000fe10fd010000000008000f00fe000000080001000a0001010800060000020000080007000a0001050800040002000000",
    "3c00000018002200dc83386b8c6d040002200000ff02fe020000000008000f00ff000000080001000a000105080007000a0001050800040002000000",
    "3c00000018002200dc83386b8c6d040002200000ff02fd030000000008000f00ff000000080001000a0001ff080007000a0001050800040002000000",
    "3c00000018002200dc83386b8c6d040002080000ff02fe020000000008000f00ff000000080001007f000000080007007f0000010800040001000000",
    "3c00000018002200dc83386b8c6d040002200000ff02fe020000000008000f00ff000000080001007f000001080007007f0000010800040001000000",
    "3c00000018002200dc83386b8c6d040002200000ff02fd030000000008000f00ff000000080001007fffffff080007007f0000010800040001000000",
];

/// A route with no lock and no metric of its own, by what names it.
fn named(kind: u8, destination: (u32, u8), table: u32, metric: u32, device: u32) -> Saved {
    Saved {
        kind,
        destination,
        tos: 0,
        table,
        metric,
        device: Some(device),
        locks: 0,
        metrics: Vec::new(),
    }
}

/// The dump a build wrote reads as the routes its printed listing names,
/// by hand from `fake_routes4::PRINTED`: the type (1 a unicast route, 2 a
/// local one, 3 a broadcast one), the destination as its address with its
/// prefix length, the table, the metric and the device's index. Each line
/// is its message with the sequence number and the port, the ninth to the
/// sixteenth byte, as zeros. A reader that took the table from the
/// route's own field would read 252 for the first two routes, whose table
/// of 10000 stands in an attribute; one that took a destination in the
/// host's byte order would read 10.0.1.0 as 0.1.0.10; and one that kept
/// the sequence number would give two runs of one table two texts.
#[test]
fn a_dump_a_build_wrote_reads_as_the_routes_its_printed_listing_names() {
    let dump = bytes(&format!("{MAGIC}{}", WRITTEN.concat()));
    let lines = saved::lines(&dump).expect("the dump is in its form");
    let listed: Vec<&str> = lines.lines().collect();
    assert_eq!(listed.len(), 11);
    assert_eq!(
        listed[0],
        line(
            "3c000000 1800 2200 00000000 00000000 02000000 fc100001 00000000 \
             08000f0010270000 0800060000020000 080005000a000101 0800040002000000"
        )
    );
    for (at, (listed, written)) in listed.iter().zip(WRITTEN).enumerate() {
        assert_eq!(
            listed[..16],
            written[..16],
            "the length, type and flags of {at}"
        );
        assert_eq!(
            listed[16..32],
            *"0000000000000000",
            "the number and port of {at}"
        );
        assert_eq!(listed[32..], written[32..], "the route of {at}");
    }
    assert_eq!(
        saved::routes(&lines),
        Some(vec![
            named(1, (0, 0), 10000, 512, 2),
            named(1, (0x0a00_0100, 24), 10000, 0, 2),
            named(1, (0, 0), 254, 512, 2),
            named(1, (0x0a00_0002, 32), 254, 512, 2),
            named(1, (0x0a00_0100, 24), 254, 512, 2),
            named(1, (0x0a00_0101, 32), 254, 512, 2),
            named(2, (0x0a00_0105, 32), 255, 0, 2),
            named(3, (0x0a00_01ff, 32), 255, 0, 2),
            named(2, (0x7f00_0000, 8), 255, 0, 1),
            named(2, (0x7f00_0001, 32), 255, 0, 1),
            named(3, (0x7fff_ffff, 32), 255, 0, 1),
        ])
    );
}

/// The message of `10.9.0.0/16 via 10.0.1.1 dev if6 metric 7 mtu lock
/// 1400`, worked by hand from the kernel's layout: the header (a length of
/// 88 bytes, the type 24 of a new route, the flags, a sequence number and
/// a port), the route's own twelve bytes (the IPv4 family, a prefix
/// length of 16, no source length, no type of service, the table 254, the
/// protocol 3, the scope 0, the type 1 and no flags), and six attributes:
/// the table (type 15), the destination (1), the metric (6), the metrics
/// (8) with the lock mask (1) of 4, the bit at the number 2 of `mtu`, and
/// the `mtu` (2) of 1400, the gateway (5) and the device's index (4).
const LOCKED: &str = "58000000 1800 2200 78563412 efcdab00 02100000 fe030001 00000000 \
                      08000f00fe000000 080001000a090000 0800060007000000 \
                      14000800 0800010004000000 0800020078050000 \
                      080005000a000101 0800040006000000";

/// The same route with `mtu 1400` and no lock: its metrics hold the
/// `mtu` alone, so the message is eight bytes shorter.
const UNLOCKED: &str = "50000000 1800 2200 78563412 efcdab00 02100000 fe030001 00000000 \
                        08000f00fe000000 080001000a090000 0800060007000000 \
                        0c000800 0800020078050000 \
                        080005000a000101 0800040006000000";

/// The payload of a metric whose value is the number `value`.
fn payload(value: u32) -> Vec<u8> {
    value.to_ne_bytes().to_vec()
}

/// The route of [`LOCKED`] and of [`UNLOCKED`], with `locks` as its mask:
/// its one metric is the `mtu`, the number 2, of 1400.
fn metered(locks: u32) -> Saved {
    Saved {
        kind: 1,
        destination: (0x0a09_0000, 16),
        tos: 0,
        table: 254,
        metric: 7,
        device: Some(6),
        locks,
        metrics: vec![(2, payload(1400))],
    }
}

fn routes_of(messages: &[&str]) -> Option<Vec<Saved>> {
    let dump = bytes(&format!("{MAGIC}{}", messages.concat()));
    saved::routes(&saved::lines(&dump).expect("the dump is in its form"))
}

/// A locked metric reads as the bit of the mask at the metric's number,
/// and the same metric with no lock as no bit: the two routes that the
/// tool's JSON holds as one object are two here. A mask reads whole: the
/// third message locks `mtu` and a `hoplimit` of 64, the numbers 2 and 10, under
/// a type of service of `0x10` in the table 10000, which stands in the
/// attribute beside the 252 of the route's own field. The flag bits of an
/// attribute's type count for no type: the fourth message marks its
/// metrics as nested, as a kernel may, and reads as the first. A reader
/// that took a metric's presence for its lock would give the first two
/// one mask.
///
/// Each metric reads with its payload in the message's order, the lock
/// mask apart: the third message holds the `mtu` of 1400 and the
/// `hoplimit` of 64, and the fifth a congestion control, the number 16,
/// whose payload is the name `reno` with the byte that ends it, beside an
/// `mtu` of 1500. A reader that kept the mask alone would give the fifth
/// message and [`UNLOCKED`] one route.
#[test]
fn a_locked_metric_reads_as_its_bit_of_the_mask_and_an_unlocked_one_as_none() {
    let both = "60000000 1800 2200 78563412 efcdab00 02100010 fc030001 00000000 \
                08000f0010270000 080001000a090000 0800060007000000 \
                1c000800 0800010004040000 0800020078050000 08000a0040000000 \
                080005000a000101 0800040006000000";
    let nested = LOCKED.replace("14000800", "14000880");
    let reno = "5c000000 1800 2200 78563412 efcdab00 02100000 fe030001 00000000 \
                 08000f00fe000000 080001000a090000 0800060007000000 \
                 18000800 08000200dc050000 0900100072656e6f00000000 \
                 080005000a000101 0800040006000000";
    assert_eq!(
        routes_of(&[LOCKED, UNLOCKED, both, &nested, reno]),
        Some(vec![
            metered(4),
            metered(0),
            Saved {
                tos: 0x10,
                table: 10000,
                metrics: vec![(2, payload(1400)), (10, payload(64))],
                ..metered(0x404)
            },
            metered(4),
            Saved {
                metrics: vec![(2, payload(1500)), (16, b"reno\0".to_vec())],
                ..metered(0)
            },
        ])
    );
}

/// Two runs of one table differ in each message's sequence number, which
/// the tool takes from its process's clock, and in its port, which names
/// the process's socket. Their lines are the same text, so a settled
/// listing run finds two runs in agreement, and a message that differs in
/// any other byte, here the metric, gives another line. Lines that kept
/// either number would differ on every run.
#[test]
fn two_runs_of_one_table_give_the_same_lines_whatever_their_numbers_and_ports() {
    let lines = |message: &str| saved::lines(&bytes(&format!("{MAGIC}{message}"))).unwrap();
    let again = LOCKED.replace("78563412 efcdab00", "79563412 f0cdab00");
    assert_ne!(bytes(&again), bytes(LOCKED), "premise: two messages");
    assert_eq!(lines(&again), lines(LOCKED));
    assert_eq!(
        lines(LOCKED),
        line(&LOCKED.replace("78563412 efcdab00", "00000000 00000000")) + "\n"
    );
    let other = LOCKED.replace("0800060007000000", "0800060008000000");
    assert_ne!(lines(&other), lines(LOCKED));
}

/// A dump of no route is the magic alone and gives no line and no route.
/// Every stream outside the form is refused, so a dump cut short or of
/// another format stands for no route: no byte, three bytes of the
/// magic, the magic as a host of the other byte order writes it, a
/// message whose length is below a header's sixteen bytes, one whose
/// length is no multiple of four, one that lacks its last four bytes, and
/// two bytes behind a whole message. A reader that passed over a tail it
/// could not read would take a dump cut inside a message for a dump of
/// the routes ahead of the cut.
#[test]
fn a_stream_that_is_cut_short_or_of_another_format_is_refused() {
    assert_eq!(saved::lines(&bytes(MAGIC)).ok(), Some(String::new()));
    assert_eq!(saved::routes(""), Some(Vec::new()));
    let short = LOCKED.replace("58000000 1800", "0c000000 1800");
    let odd = LOCKED.replace("58000000 1800", "56000000 1800");
    let cut = &line(LOCKED)[..2 * 84];
    let rows: [(&str, String); 7] = [
        ("no byte", String::new()),
        ("three bytes of the magic", "241231".to_owned()),
        (
            "the magic in the other byte order",
            format!("45311224{LOCKED}"),
        ),
        ("a length of twelve bytes", format!("{MAGIC}{short}")),
        ("a length of 86 bytes", format!("{MAGIC}{odd}")),
        (
            "a message without its last four bytes",
            format!("{MAGIC}{cut}"),
        ),
        ("two bytes behind a message", format!("{MAGIC}{LOCKED}5800")),
    ];
    for (name, stream) in rows {
        let answer = saved::lines(&bytes(&stream)).map_err(|error| error.kind());
        assert_eq!(answer, Err(std::io::ErrorKind::InvalidData), "{name}");
    }
    let whole = format!("{MAGIC}{UNLOCKED}{LOCKED}");
    assert_eq!(
        saved::lines(&bytes(&whole))
            .ok()
            .map(|lines| lines.lines().count()),
        Some(2),
        "the control: two whole messages"
    );
}

/// A line or a message outside the form gives no route, and the whole
/// dump with it: the capture then refuses, and takes no lock from the
/// routes it could read. Each row changes [`LOCKED`] in one place. A
/// reader that took the first of two attributes of one type, or passed
/// over an attribute it could not cut, would read a lock from a message
/// whose bytes name two devices or end inside an attribute.
#[test]
fn a_line_or_a_message_outside_its_form_gives_no_route() {
    let read = |digits: &str| saved::routes(&(line(digits) + "\n"));
    assert_eq!(read(LOCKED), Some(vec![metered(4)]), "the control");
    let spaced = |from: &str, to: &str| {
        assert!(LOCKED.contains(from), "premise: {from}");
        LOCKED.replacen(from, to, 1)
    };
    // The length of the message grows with an attribute it gains.
    let longer = |from: &str, to: &str, length: &str| {
        spaced(from, to).replacen("58000000 1800", &format!("{length} 1800"), 1)
    };
    let rows: [(&str, String); 16] = [
        ("digits in capitals", line(LOCKED).to_uppercase()),
        ("a digit too few", line(LOCKED)[1..].to_owned()),
        (
            "a line one byte short of its length",
            line(LOCKED)[..2 * 87].to_owned(),
        ),
        ("a blank line", String::new()),
        (
            "the type of a deleted route",
            spaced("1800 2200", "1900 2200"),
        ),
        (
            "the type that ends a dump",
            spaced("1800 2200", "0300 2200"),
        ),
        ("the IPv6 family", spaced("02100000", "0a100000")),
        (
            "an attribute of three bytes",
            spaced("08000f00", "03000f00"),
        ),
        (
            "an attribute that passes the message's end",
            spaced("0800040006000000", "0c00040006000000"),
        ),
        (
            "two devices",
            longer(
                "0800040006000000",
                "0800040006000000 0800040007000000",
                "60000000",
            ),
        ),
        (
            "a table of two bytes",
            spaced("08000f00fe000000", "06000f00fe000000"),
        ),
        (
            "two blocks of metrics",
            longer(
                "080005000a000101",
                "0c000800 0800020078050000 080005000a000101",
                "64000000",
            ),
        ),
        (
            "two lock masks",
            longer(
                "14000800 0800010004000000",
                "1c000800 0800010004000000 0800010004000000",
                "60000000",
            ),
        ),
        (
            "a lock mask of two bytes",
            spaced("0800010004000000", "0600010004000000"),
        ),
        (
            "two values of one metric",
            longer(
                "0800020078050000",
                "0800020078050000 08000200dc050000",
                "60000000",
            )
            .replacen("14000800", "1c000800", 1),
        ),
        (
            "a metric that passes the end of its block",
            spaced("0800020078050000", "0c00020078050000"),
        ),
    ];
    for (name, changed) in rows {
        assert_eq!(read(&changed), None, "{name}");
        assert_eq!(
            saved::routes(&format!("{}\n{}\n", line(UNLOCKED), line(&changed))),
            None,
            "{name}, behind a whole message"
        );
    }
}
