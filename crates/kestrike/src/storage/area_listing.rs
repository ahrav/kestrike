//! The kernel's listing of this process's memory areas, read by tests of the Linux platform's mappings.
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

use std::fs::File;
use std::io::{BufRead, BufReader};

/// One area of the listing: its address range, with `end` exclusive, and its flag words in the listing's order.
/// An area whose `VmFlags:` line the listing lacks holds no flag word.
#[derive(Debug)]
pub(crate) struct Area {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) flags: Vec<String>,
}

impl Area {
    pub(crate) fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|held| held == flag)
    }
}

/// Each area of the calling process that overlaps `base..base + len`, in address order.
///
/// # Panics
///
/// If the listing cannot be read.
pub(crate) fn areas_over(base: usize, len: usize) -> Vec<Area> {
    let mut listing = BufReader::new(File::open("/proc/self/smaps").unwrap());
    let mut areas = Vec::new();
    // The area whose lines are being read, where it overlaps the range.
    let mut open: Option<Area> = None;
    let mut line = String::new();
    while listing.read_line(&mut line).unwrap() > 0 {
        if let Some((range, _)) = line.split_once(' ')
            && let Some((start, end)) = range.split_once('-')
            && let (Ok(start), Ok(end)) = (
                usize::from_str_radix(start, 16),
                usize::from_str_radix(end, 16),
            )
        {
            areas.extend(open.take());
            open = (start < base + len && base < end).then(|| Area {
                start,
                end,
                flags: Vec::new(),
            });
        } else if let Some(area) = open.as_mut()
            && let Some(rest) = line.strip_prefix("VmFlags:")
        {
            area.flags = rest.split_whitespace().map(str::to_owned).collect();
        }
        line.clear();
    }
    areas.extend(open);
    areas
}

/// Asserts that at least one area overlaps the `(base, len)` range of the mapping `name` and that each of them
/// carries every word of `flags`, and prints the count read for each word.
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
