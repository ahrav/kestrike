//! The host's own list of leap seconds, which extends the build's table of month ends behind its date.
//!
//! Invariants owned by this module:
//!
//! - EXTENDS-ONLY: a list adds its leap seconds and its date behind the build's date, and nothing up to it. A list that names other seconds there than the build's table, that ends no later, or that contradicts itself adds nothing.
//! - REFUSED-ALONE: a list that cannot be used leaves the build's table as it stands, with one cause, and refuses no start.

use std::io::Read;
use std::path::Path;

use super::clock::{LEAPS, Leaps, next_month};
use super::clock_writer::open_input;

/// The list of the International Earth Rotation and Reference Systems Service as the package `tzdata` lays it on the host.
pub(crate) const HOST_LIST: &str = "/usr/share/zoneinfo/leap-seconds.list";

/// The list counts seconds from the start of 1900, 70 years and 17 leap days ahead of the Unix epoch.
const EPOCH: u64 = 2_208_988_800;

/// The most bytes of a list that are read, about thirteen times what the list holds.
const LIST_MAX: u64 = 1 << 16;

/// Why a host's list adds nothing to the build's table, in the order the checks run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeapRefusal {
    /// The list is absent, is no file, cannot be read or is longer than a list is.
    Unreadable,
    /// A line does not parse, or the list lacks one of its dates, its checksum or its rows.
    Malformed,
    /// The list's checksum is not that of its dates and rows.
    Checksum,
    /// The list expires no later than the build's table, which is no fault: the build knows all that the list does.
    Older,
    /// The list contradicts itself, with a leap second or its last update behind its own expiry, which is asked ahead of `Older`. Or up to the build's date it names another set of leap seconds than the build's table.
    Contradicts,
}

/// Where the date came from up to which a volume's loads know the month ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeapSource {
    /// The build's table. `Some` holds why the host's list added nothing, and `None` says that no list was asked.
    Build(Option<LeapRefusal>),
    /// The host's list, which extends the build's table.
    Host,
}

/// The date up to which a volume's loads know the month ends, in seconds since the Unix epoch, and its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeapReport {
    pub known_until: u64,
    pub source: LeapSource,
}

impl Default for LeapReport {
    fn default() -> Self {
        Self {
            known_until: LEAPS.known_until,
            source: LeapSource::Build(None),
        }
    }
}

/// The month ends that a volume's loads count by: the build's table, and behind its date what the host's list adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeapTable {
    seconds: Vec<(u64, i64)>,
    pub(crate) report: LeapReport,
}

impl LeapTable {
    /// The build's table with the leap seconds `added` behind its date, known up to `known_until` by `source`.
    pub(crate) fn new(added: &[(u64, i64)], known_until: u64, source: LeapSource) -> Self {
        let seconds = [LEAPS.seconds, added].concat();
        let report = LeapReport {
            known_until,
            source,
        };
        Self { seconds, report }
    }

    /// The build's table, with `refused` as why the host's list added nothing.
    pub(crate) fn build(refused: Option<LeapRefusal>) -> Self {
        Self::new(&[], LEAPS.known_until, LeapSource::Build(refused))
    }

    /// The build's table, extended by the list at `path` where that list can be used. It reads the file, so it can block.
    pub(crate) fn of_host(path: &Path) -> Self {
        let text = read(path);
        Self::extended(text.as_deref())
    }

    /// The build's table, extended by the list `text` where that list can be used. `None` is a list that cannot be read.
    pub(crate) fn extended(text: Option<&[u8]>) -> Self {
        let list = text.ok_or(LeapRefusal::Unreadable).and_then(parsed);
        match list.and_then(behind) {
            Ok((known_until, added)) => Self::new(&added, known_until, LeapSource::Host),
            Err(refused) => Self::build(Some(refused)),
        }
    }

    pub(crate) fn leaps(&self) -> Leaps<'_> {
        Leaps {
            seconds: &self.seconds,
            known_until: self.report.known_until,
        }
    }
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = open_input(path, 0, false).ok()?;
    file.take(LIST_MAX + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIST_MAX).then_some(bytes)
}

/// A list's date of expiry and its leap seconds, in [`Leaps`]' form.
type List = (u64, Vec<(u64, i64)>);

/// The leap seconds of a list behind the build's date, with the list's date.
fn behind((until, mut seconds): List) -> Result<List, LeapRefusal> {
    if until <= LEAPS.known_until {
        return Err(LeapRefusal::Older);
    }
    // The build's table leaves out the leap seconds ahead of its first one.
    seconds.retain(|(at, _)| *at >= LEAPS.seconds[0].0);
    let added = seconds.split_off(seconds.partition_point(|(at, _)| *at <= LEAPS.known_until));
    if seconds != LEAPS.seconds {
        return Err(LeapRefusal::Contradicts);
    }
    Ok((until, added))
}

/// Parses a list: the line `#$` holds its last update, `#@` its date of expiry and `#h` its checksum, every other line from a `#` on is a comment, and each row holds the instant from which a count of leap seconds stands, and that count. The checksum is the SHA-1 of the digits of the two dates and of the rows, in that order.
fn parsed(text: &[u8]) -> Result<List, LeapRefusal> {
    let malformed = LeapRefusal::Malformed;
    let text = std::str::from_utf8(text).map_err(|_| malformed)?;
    let mut marked = [None; 3];
    let mut digits = String::new();
    let mut rows: Vec<(u64, i64)> = Vec::new();
    for line in text.lines() {
        let mark = ["#$", "#@", "#h"]
            .iter()
            .position(|mark| line.starts_with(mark));
        if let Some(mark) = mark {
            if marked[mark].replace(line[2..].trim()).is_some() {
                return Err(malformed);
            }
            continue;
        }
        let row = line.split('#').next().unwrap_or_default();
        match row.split_whitespace().collect::<Vec<_>>()[..] {
            [] => {}
            [at, count] => {
                rows.push((number(at)?, number(count)? as i64));
                digits.extend([at, count]);
            }
            _ => return Err(malformed),
        }
    }
    let [Some(updated), Some(expires), Some(checksum)] = marked else {
        return Err(malformed);
    };
    let late = number(updated)? > number(expires)?;
    let until = unix(number(expires)?)?;
    let words = checksum.split_whitespace();
    let words: Result<Vec<u32>, _> = words.map(|word| u32::from_str_radix(word, 16)).collect();
    let words = words.map_err(|_| malformed)?;
    let mut seconds = Vec::new();
    for pair in rows.windows(2) {
        let [(before, from), (at, to)] = [pair[0], pair[1]];
        let second = unix(at)?;
        let day = second / 86_400;
        let month = second % 86_400 == 0 && day > 0 && next_month(day - 1) == day;
        if at <= before || (to - from).abs() != 1 || !month {
            return Err(malformed);
        }
        seconds.push((second, to - from));
    }
    if words.len() != 5 || seconds.is_empty() {
        return Err(malformed);
    }
    if words != sha1(format!("{updated}{expires}{digits}").as_bytes()) {
        return Err(LeapRefusal::Checksum);
    }
    // A list speaks for the time up to its expiry, so nothing that it says of later time can be trusted.
    if late || seconds.iter().any(|(at, _)| *at > until) {
        return Err(LeapRefusal::Contradicts);
    }
    Ok((until, seconds))
}

/// The value of `word`, which holds nothing but digits and stays far below what nanoseconds since the Unix epoch can count.
fn number(word: &str) -> Result<u64, LeapRefusal> {
    let digits = word.bytes().all(|byte| byte.is_ascii_digit());
    let value = word.parse().ok().filter(|value| digits && *value < 1 << 33);
    value.ok_or(LeapRefusal::Malformed)
}

/// The instant `seconds` of the list as seconds since the Unix epoch.
fn unix(seconds: u64) -> Result<u64, LeapRefusal> {
    seconds.checked_sub(EPOCH).ok_or(LeapRefusal::Malformed)
}

/// The SHA-1 of `text` (FIPS 180-4), which the list's format names. It guards against a damaged list and not against a forged one.
pub(super) fn sha1(text: &[u8]) -> [u32; 5] {
    let mut sum = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0_u32,
    ];
    let mut padded = [text, &[0x80]].concat();
    padded.resize((text.len() + 9).next_multiple_of(64) - 8, 0);
    padded.extend((text.len() as u64 * 8).to_be_bytes());
    for block in padded.as_chunks::<64>().0 {
        let mut words = [0_u32; 80];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for at in 16..80 {
            let mixed = words[at - 3] ^ words[at - 8] ^ words[at - 14] ^ words[at - 16];
            words[at] = mixed.rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = sum;
        for (at, word) in words.iter().enumerate() {
            let (mixed, constant) = match at / 20 {
                0 => ((b & c) | (!b & d), 0x5A82_7999),
                1 => (b ^ c ^ d, 0x6ED9_EBA1),
                2 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6_u32),
            };
            let next = [a.rotate_left(5), mixed, e, constant, *word];
            let next = next.into_iter().fold(0, u32::wrapping_add);
            (a, b, c, d, e) = (next, a, b.rotate_left(30), c, d);
        }
        for (sum, word) in sum.iter_mut().zip([a, b, c, d, e]) {
            *sum = sum.wrapping_add(word);
        }
    }
    sum
}
