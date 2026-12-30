//! The kernel's listing of this process's memory areas.
//! An area's `AnonHugePages:` line states its anonymous huge-page bytes in kB.
//!
//! `/proc/self/smaps` gives each area a header line that opens with the area's address range, and below it a
//! `VmFlags:` line with a two-letter word for each flag of the area that the kernel names there: `dd` for
//! `VM_DONTDUMP`, `ht` for `VM_HUGETLB`, `nh` for `VM_NOHUGEPAGE` and `hg` for `VM_HUGEPAGE`. The kernel
//! lists a mapping as one area, as several, or inside an area that also holds a neighbour of the same flags,
//! so a caller reads every area that overlaps its range and counts them at the read.
//!
//! While a range stays mapped, the areas over it are its owner's. A released range is free for the next mapping
//! of any thread, so a case that reads the listing behind a release runs in a process where no other thread
//! maps. The reader's own allocations do not grow with the listing: one buffer of the standard reader's size,
//! one line, and the areas it keeps. A case that reads behind a release depends on that, since an allocator may
//! map memory for a large block and the kernel can place such a mapping on the range just released.
//!
//! Neither rules out a mapping that a runtime under the case makes on the reading thread itself, as a
//! sanitizer's does between a release and the read. A case that reads behind a release therefore counts the
//! areas that its released mapping could be: behind the release of an inaccessible mapping, those whose
//! `VmFlags:` line holds neither `rd` nor `wr`, the words of read and of write access.

use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, BufReader};

use super::mapping::Region;

/// `end` is exclusive. `huge` holds the `AnonHugePages:` count in bytes, or `None` if the line is missing. `flags` preserves the order of the `VmFlags:` words.
#[derive(Debug)]
pub(crate) struct Area {
    pub(crate) start: usize,
    pub(crate) end: usize,
    huge: Option<usize>,
    #[cfg(test)]
    pub(crate) flags: Vec<String>,
}

impl Area {
    fn over(&self, base: usize, len: usize) -> bool {
        self.start < base + len && base < self.end
    }

    #[cfg(test)]
    pub(crate) fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|held| held == flag)
    }
}

/// The reason a [`HugeShare`] holds no byte count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagesUnread {
    /// The listing failed to open or read, or holds a malformed or repeated count (`InvalidData`).
    Listing(io::ErrorKind),
    /// The overlapping areas leave a gap in the mapping or extend past it.
    Bounds,
    /// An area of the mapping has no `AnonHugePages:` line.
    Count,
}

impl fmt::Display for PagesUnread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Listing(kind) => write!(f, "/proc/self/smaps: {kind}"),
            Self::Bounds => f.write_str("its areas in /proc/self/smaps have other bounds"),
            Self::Count => f.write_str("an area of it in /proc/self/smaps states no huge pages"),
        }
    }
}

/// `bytes` is the mapping's length; `huge` is the sum of its areas' `AnonHugePages:` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HugeShare {
    pub region: Region,
    pub bytes: usize,
    pub huge: Result<usize, PagesUnread>,
}

impl fmt::Display for HugeShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = self.bytes;
        let region = match self.region {
            Region::Root => "root",
            Region::Control => "control",
            Region::Index => "index",
            Region::Buffers => "buffer",
        };
        match self.huge {
            Ok(huge) => write!(f, "{huge} of the {region} mapping's {bytes} bytes"),
            Err(unread) => write!(
                f,
                "unread of the {region} mapping's {bytes} bytes ({unread})"
            ),
        }
    }
}

pub(super) fn listing() -> io::Result<BufReader<File>> {
    File::open("/proc/self/smaps").map(BufReader::new)
}

/// `huge` is `Ok` only if the areas over the mapping cover exactly `base..base + len` and each has a count.
pub(super) fn huge_shares(
    listing: io::Result<impl BufRead>,
    mappings: &[(Region, usize, usize)],
) -> Vec<HugeShare> {
    let kept = |area: &Area| (mappings.iter()).any(|&(_, base, len)| area.over(base, len));
    let areas = listing.and_then(|listing| listed(listing, kept));
    let areas = areas.map_err(|error| PagesUnread::Listing(error.kind()));
    let share = |&(region, base, len): &(Region, usize, usize)| HugeShare {
        region,
        bytes: len,
        huge: areas.as_ref().map_err(|unread| *unread).and_then(|areas| {
            let (mut at, mut huge) = (base, 0);
            for area in areas.iter().filter(|area| area.over(base, len)) {
                if area.start != at {
                    return Err(PagesUnread::Bounds);
                }
                at = area.end;
                huge += area.huge.ok_or(PagesUnread::Count)?;
            }
            (at == base + len)
                .then_some(huge)
                .ok_or(PagesUnread::Bounds)
        }),
    };
    mappings.iter().map(share).collect()
}

/// Each area of the calling process that overlaps `base..base + len`, in address order.
///
/// # Panics
///
/// If the listing cannot be read.
#[cfg(test)]
pub(crate) fn areas_over(base: usize, len: usize) -> Vec<Area> {
    let over = |area: &Area| area.over(base, len);
    listing().and_then(|listing| listed(listing, over)).unwrap()
}

fn huge_bytes(count: &str, room: usize) -> Option<usize> {
    let kilobytes = count.trim().strip_suffix(" kB")?;
    let bytes = kilobytes.parse::<usize>().ok()?.checked_mul(1024)?;
    (bytes <= room).then_some(bytes)
}

/// `listed` propagates read errors and returns `InvalidData` for a malformed or repeated count in a kept area.
fn listed(mut listing: impl BufRead, kept: impl Fn(&Area) -> bool) -> io::Result<Vec<Area>> {
    let mut areas = Vec::new();
    let mut open: Option<Area> = None;
    let mut line = String::new();
    while listing.read_line(&mut line)? > 0 {
        if let Some((range, _)) = line.split_once(' ')
            && let Some((start, end)) = range.split_once('-')
            && let (Ok(start), Ok(end)) = (
                usize::from_str_radix(start, 16),
                usize::from_str_radix(end, 16),
            )
        {
            areas.extend(open.take());
            let area = Area {
                start,
                end,
                huge: None,
                #[cfg(test)]
                flags: Vec::new(),
            };
            open = kept(&area).then_some(area);
        } else if let Some(area) = open.as_mut() {
            if let Some(count) = line.strip_prefix("AnonHugePages:") {
                let bytes = huge_bytes(count, area.end.saturating_sub(area.start));
                let once = bytes.filter(|_| area.huge.is_none());
                area.huge = Some(once.ok_or(io::ErrorKind::InvalidData)?);
            }
            #[cfg(test)]
            if let Some(rest) = line.strip_prefix("VmFlags:") {
                area.flags = rest.split_whitespace().map(str::to_owned).collect();
            }
        }
        line.clear();
    }
    areas.extend(open);
    Ok(areas)
}

/// Asserts that at least one area overlaps the `(base, len)` range of the mapping `name` and that each of them
/// carries every word of `flags`, and prints the count read for each word.
#[cfg(test)]
pub(crate) fn assert_on_every_area(name: &str, (base, len): (usize, usize), flags: &[&str]) {
    let areas = areas_over(base, len);
    assert!(!areas.is_empty(), "no area overlaps the {name} mapping");
    for flag in flags {
        let carrying = areas.iter().filter(|area| area.has(flag)).count();
        eprintln!(
            "observe: area-flags {name} {flag} on {carrying} of {} areas",
            areas.len()
        );
        assert!(
            carrying == areas.len(),
            "{flag} on {carrying} of {} areas of the {name} mapping: {areas:?}",
            areas.len()
        );
    }
}
