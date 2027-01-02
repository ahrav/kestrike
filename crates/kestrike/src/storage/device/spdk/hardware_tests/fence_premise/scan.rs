//! The scans of a trial's region behind its fence. Each scan reads the region whole through the persistence
//! contract's reader, on a slot of the interval counted from the fence's end, and is compared with the scan before
//! it: a block that differs between two ordered scans is a landing. A slot that passed is recorded as missed and
//! never made up, and a change ahead of a block's first read is never seen.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::cell::tools::hex;
use super::handoff::HOLDERS_MOST;
use super::pace::Pace;
use super::stamp::{BLOCK, Form, Stamp, UNIT};
use crate::storage::device::disk_contract::PICKS;
use crate::storage::device::persistence_contract::{first_difference, read_units};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, Classification, CommandToken, CompletionSink, DeviceRange, Disk, PoolKind,
};

/// The token of the one write an issuer plants in a control. No read of a scan carries it: the reader's
/// tokens stand under another phase.
pub(super) const PLANT: CommandToken = CommandToken::from_raw(0x5a << 32);
/// The token of the issuer's read of the plant's unit immediately ahead of the plant.
pub(super) const AHEAD: CommandToken = CommandToken::from_raw(0x5b << 32);

/// One read of the whole region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Scan {
    /// The scan's slot: it was planned at the fence's end plus `slot` intervals. The closing scan of a case has
    /// none.
    pub(super) slot: Option<u64>,
    pub(super) start: u64,
    pub(super) end: u64,
    /// The SHA-256 of the image the scan read.
    pub(super) digest: [u8; 32],
}

impl Scan {
    /// The scan's name in a record and in its image's file.
    fn name(&self) -> String {
        match self.slot {
            Some(slot) => format!("scan-{slot}"),
            None => "closing".to_owned(),
        }
    }

    fn json(&self) -> Value {
        json!([self.slot, self.start, self.end, hex(&self.digest)])
    }
}

/// The file an image was saved to, or why the save failed, in words.
pub(super) type Saved = Result<PathBuf, String>;

/// An image's file as a line cites it: by its name, which stands beside the record. A side makes the name from
/// its record's stem and its own words, so the citation is the name's exact text whatever the record directory's
/// path holds, bytes that are no UTF-8 among them.
fn cited(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn saved(image: &Saved) -> Value {
    match image {
        Ok(path) => json!({"image": cited(path)}),
        Err(why) => json!({"unsaved": why}),
    }
}

/// The first block that differed between two ordered scans behind a fence's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Landing {
    /// The block's number on the device, in blocks of [`BLOCK`] bytes.
    pub(super) block: u64,
    /// The stamp the later scan read where the block first differs, which names the write that landed.
    pub(super) stamp: Option<Stamp>,
    /// The earlier and the later scan, each with its image's file.
    pub(super) scans: [(Scan, Saved); 2],
}

impl Landing {
    /// What the trial's `LANDING` line says of this landing: the block, its stamp as
    /// `form/nonce/trial/sequence/block`, and both scans with their times and the names of their image files.
    pub(super) fn line(&self) -> String {
        let stamp = self.stamp.as_ref().map_or("none".to_owned(), |stamp| {
            let (form, nonce, trial) = (stamp.form.name(), stamp.nonce, stamp.trial);
            format!(
                "{form}/{nonce:#018x}/{trial}/{}/{}",
                stamp.sequence, stamp.block
            )
        });
        let side = |(scan, image): &(Scan, Saved)| {
            let image = image
                .as_ref()
                .map_or_else(|why| format!("unsaved ({why})"), |path| cited(path));
            format!("{}@{}..{}:{image}", scan.name(), scan.start, scan.end)
        };
        let [earlier, later] = &self.scans;
        format!(
            "block={} stamp={stamp} scans={},{}",
            self.block,
            side(earlier),
            side(later)
        )
    }

    fn json(&self) -> Value {
        let side =
            |(scan, image): &(Scan, Saved)| json!({"scan": scan.json(), "file": saved(image)});
        json!({
            "block": self.block,
            "stamp": self.stamp.as_ref().map(Stamp::json),
            "scans": self.scans.iter().map(side).collect::<Vec<_>>(),
        })
    }
}

/// Where a side saves its images: files of their own beside the record, named from its stem.
#[derive(Debug, Clone)]
pub(super) struct Images(pub(super) PathBuf);

impl Images {
    /// Saves `image` as the new file of trial `trial` named `name`, readable by its owner alone and synced with
    /// its directory entry. An entry that already stands at the name, a symbolic link among them, is left as it
    /// is and the image is unsaved: no save writes through an entry or over an image a line cites. A landing is
    /// recorded with or without its images.
    fn save(&self, trial: u32, name: &str, image: &[Vec<u8>]) -> Saved {
        use std::os::unix::fs::OpenOptionsExt;
        let mut path = self.0.clone().into_os_string();
        path.push(format!(".trial-{trial}.{name}.image"));
        let path = PathBuf::from(path);
        let write = |path: &Path| {
            let mut new = std::fs::OpenOptions::new();
            let mut file = new.write(true).create_new(true).mode(0o600).open(path)?;
            for unit in image {
                std::io::Write::write_all(&mut file, unit)?;
            }
            file.sync_all()?;
            crate::bind::Mappings::sync_directory_of(path)
        };
        match write(&path) {
            Ok(()) => Ok(path),
            Err(error) => Err(format!("{:?}", error.kind())),
        }
    }
}

/// A scan with its image, and the file that already holds that image where one does.
#[derive(Debug)]
struct Imaged {
    scan: Scan,
    image: Vec<Vec<u8>>,
    file: Option<PathBuf>,
}

/// The one stamped write an issuer plants in a control, into a unit of the control's region, through the driver
/// that scans: where it goes, when it is due, how its write ended, and whether the scans showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Plant {
    /// The nanoseconds behind the fence's end at which the plant is due; it is written behind the scan that
    /// ends at or behind that time and ahead of the next slot.
    pub(super) due: u64,
    /// The unit of the region the plant goes to, counted from the region's first.
    pub(super) unit: usize,
    /// The stamp of the unit's first block, which holds that block's number on the device; each later block
    /// of the unit holds its own. Its form is the plant's, which no writer stamps.
    pub(super) stamp: Stamp,
    /// The start and the end of the plant's write on the side's clock, where it ended with success.
    pub(super) written: Option<(u64, u64)>,
    /// Why no plant stands, in words: the write failed, had no end, or was withheld.
    pub(super) unwritten: Option<String>,
    /// Whether the trial's landing is this plant: the first unit that differs between the two scans around
    /// the write is the plant's unit, and the later scan holds the plant's bytes there whole.
    pub(super) shown: bool,
}

impl Plant {
    /// The bytes of the plant's unit: each block stamped with the plant's stamp and its own number.
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = vec![0; UNIT as usize];
        self.stamp.fill(&mut bytes);
        bytes
    }

    fn json(&self) -> Value {
        json!({
            "due_ns": self.due,
            "unit": self.unit,
            "block": self.stamp.block,
            "stamp": self.stamp.json(),
            "written": self.written.map(|(start, end)| [start, end]),
            "unwritten": self.unwritten,
            "shown": self.shown,
        })
    }
}

/// What the scans of one trial's region showed.
#[derive(Debug, Default)]
pub(super) struct Scans {
    pub(super) scans: Vec<Scan>,
    /// The slots that passed with no scan started on them.
    pub(super) missed: Vec<u64>,
    /// The nanoseconds from the fence's start to the first scan's end, which no scan covers.
    pub(super) blind: Option<u64>,
    pub(super) landing: Option<Landing>,
    /// A control's plant, from the start of its watch. A trial has none.
    pub(super) plant: Option<Plant>,
    /// In a control whose scans showed its plant, the first unit beside the plant's that differed between two
    /// ordered scans, in the plant's gap or in a later one: a landing that is not the plant's.
    pub(super) beside: Option<Landing>,
    /// Why a scan gave no image; no further scan of these scans follows it.
    pub(super) failure: Option<String>,
    /// Whether the failure is a read's: the driver may then hold that read, and takes no further command.
    pub(super) halted: bool,
    /// The newest scan with its image, while the trial's window runs.
    newest: Option<Imaged>,
    /// The trial's last scan and its image's file, once the window ended.
    pub(super) last: Option<(Scan, Saved)>,
}

/// What a trial's scans are taken with: the side's clock, where its images go, the trial, the region's first byte
/// and its length in whole units, and the window and the interval of the scans' slots in nanoseconds.
pub(super) struct View<'v> {
    pub(super) pace: &'v dyn Pace,
    pub(super) images: Images,
    pub(super) trial: u32,
    pub(super) region: u64,
    pub(super) region_bytes: u64,
    pub(super) window: u64,
    pub(super) interval: u64,
    /// For a control, the unit of the region its plant goes to, the nanoseconds behind the fence's end at
    /// which it is due, and the nonce its stamp carries, the side's own.
    pub(super) plant: Option<(u64, u64, u64)>,
}

/// What one call of [`Scans::scan`] did.
enum Scanned {
    /// The scan gave an image and is recorded, a window's scan on the slot it is credited to.
    Taken(Option<u64>),
    /// The scan's start lay behind the window's end: no read was submitted.
    Expired,
    /// The read gave no image: the scans are halted. A window's scan holds the slot its start fell on.
    Failed(Option<u64>),
}

impl Scans {
    /// One scan: reads the region whole, records the scan, and compares its image with the scan before it for the
    /// trial's first landing. A read that gave no image halts the scans. In a control the first landing is the
    /// plant's where it is the plant's unit and this scan holds the plant's bytes there whole; the scan then
    /// reads on for the first other unit that differs, in this pair of scans and in each later one.
    ///
    /// `fence_end` is the fence's end for a scan of the window, and `None` for a closing scan, which has no slot.
    /// A window's scan prepares its ranges, reads the clock once, immediately ahead of its read, and is admitted,
    /// credited and recorded by that one reading: with F the fence's end, W the window and I the interval, it is
    /// taken only where `0 <= start - F <= W`, on slot `floor((start - F) / I)`. A start behind the window's end
    /// submits no read.
    ///
    /// # Safety
    ///
    /// `disk` holds no outstanding command, and once a read of a scan failed, which `halted` holds, the caller
    /// submits nothing more through `disk`. The caller keeps the two duties of [`read_units`] for every driver, a
    /// simulated device's among them. On an unwind out of this call it aborts the process, or, for a simulated
    /// device alone, never again lets a call of the driver or of a control of that device run a command of it,
    /// neither before the arena is dropped nor behind it. Behind a failed read it ends `disk` through a proven
    /// stop before the arena unmaps, or, for a simulated device, never again calls the driver or a control of it.
    ///
    /// # Panics
    ///
    /// When a unit is no whole count of the device's blocks.
    unsafe fn scan<D: Disk>(
        &mut self,
        disk: &mut D,
        arena: &BufferArena<TestPlatform>,
        view: &View<'_>,
        fence_end: Option<u64>,
    ) -> Scanned {
        assert!(UNIT.is_multiple_of(disk.geometry().block_size));
        let region = view.region;
        let unit = |at: u64| DeviceRange::new(region + at * u64::from(UNIT), UNIT);
        let ranges: Vec<DeviceRange> = (0..view.region_bytes / u64::from(UNIT))
            .map(|at| unit(at).expect("a unit of the region"))
            .collect();
        let start = view.pace.now();
        let slot = match fence_end {
            None => None,
            Some(end) => {
                let behind = start.checked_sub(end);
                let Some(behind) = behind.filter(|behind| *behind <= view.window) else {
                    return Scanned::Expired;
                };
                Some(behind / view.interval)
            }
        };
        // SAFETY: the caller's contract is `read_units`' own, and each range is one unit, which the assertion above holds to whole blocks of this device.
        let read = unsafe { read_units(disk, arena, &ranges, &mut || view.pace.turn()) };
        let image = match read {
            Ok(image) => image,
            Err(failure) => {
                self.failure = Some(format!("a scan failed: {failure:?}"));
                self.halted = true;
                return Scanned::Failed(slot);
            }
        };
        // The scan ends where its read returned: the time the digest takes is no part of it.
        let end = view.pace.now();
        let mut digest = Sha256::new();
        image.iter().for_each(|unit| digest.update(unit));
        let scan = Scan {
            slot,
            start,
            end,
            digest: digest.finalize().into(),
        };
        // The file that holds this scan's image, where a landing saved it.
        let mut kept = None;
        if let Some(earlier) = &self.newest {
            // Each side of a landing of this scan is saved once, whatever count of landings names it. The
            // earlier side of a closing scan is the file that already holds its image, so a closing landing
            // saves that image no second time. A window's landing on the trial's last scan leaves that scan's
            // image in two files, the slot's and the window's last, which the watch saves whatever landed.
            let mut before: Option<Saved> = earlier.file.clone().map(Ok);
            let mut after: Option<Saved> = None;
            let mut landing = |unit: usize| {
                let save = |scan: &Scan, image| view.images.save(view.trial, &scan.name(), image);
                let before = before.get_or_insert_with(|| save(&earlier.scan, &earlier.image));
                let after = after.get_or_insert_with(|| save(&scan, &image));
                let differs = earlier.image[unit].iter().zip(&image[unit]);
                let at = differs
                    .take_while(|(before, after)| before == after)
                    .count();
                Landing {
                    block: (region + unit as u64 * u64::from(UNIT) + at as u64) / BLOCK as u64,
                    stamp: Stamp::at(&image[unit], at),
                    scans: [(earlier.scan, before.clone()), (scan, after.clone())],
                }
            };
            // The first unit from `from` on that differs between the two scans.
            let differs = |from: usize| {
                let unit = first_difference(&earlier.image[from..], &image[from..]);
                unit.map(|unit| from + unit)
            };
            if self.landing.is_none() {
                if let Some(unit) = differs(0) {
                    self.landing = Some(landing(unit));
                    // A control's landing is its plant only where it is the plant's unit and this scan holds
                    // the plant's bytes there whole. The units behind it are then read on, so that a second
                    // change in the plant's gap is no part of the plant.
                    let plant = self.plant.as_mut().filter(|plant| {
                        let written = plant.written.is_some() && plant.unit == unit;
                        written && image[unit] == plant.bytes()
                    });
                    if let Some(plant) = plant {
                        plant.shown = true;
                        self.beside = differs(unit + 1).map(&mut landing);
                    }
                }
            } else if self.sighted() && self.beside.is_none() {
                // Behind a control's plant every later pair of scans is compared as well: a unit that
                // differs there is a landing that is not the plant's.
                self.beside = differs(0).map(&mut landing);
            }
            kept = after.and_then(Result::ok);
        }
        self.scans.push(scan);
        self.newest = Some(Imaged {
            scan,
            image,
            file: kept,
        });
        Scanned::Taken(slot)
    }

    /// Whether the scans showed the control's plant as the trial's landing.
    pub(super) fn sighted(&self) -> bool {
        self.plant.as_ref().is_some_and(|plant| plant.shown)
    }

    /// Plants the control's write, behind the newest scan and ahead of the next: one stamped write of the
    /// plant's unit through `disk`, the driver that scans. Immediately ahead of it the unit is read: where it
    /// differs from the newest scan's image, a change came behind that scan, and the plant is withheld, so
    /// that the next scan reads that change as the landing it is and no plant lies over it. A landing on the
    /// plant's unit between that read's return and the plant's write is overwritten and read as the plant,
    /// which the header's limits state. A read or a write that did not end with success fails the scans, and
    /// one with no terminal within its picks halts them, as a scan's failed read does.
    ///
    /// # Safety
    ///
    /// As for [`scan`](Self::scan), with a plant's command that stayed out as the failed read.
    unsafe fn planted<D: Disk>(
        &mut self,
        disk: &mut D,
        arena: &BufferArena<TestPlatform>,
        view: &View<'_>,
    ) {
        let (Some(plant), Some(newest)) = (self.plant.as_mut(), self.newest.as_ref()) else {
            return;
        };
        let start = view.region + plant.unit as u64 * u64::from(UNIT);
        let range = DeviceRange::new(start, UNIT).expect("a unit of the region");
        // SAFETY: the caller's contract is `command`'s: the scans' reads have ended, so the driver holds no command.
        let ahead = unsafe { command(disk, arena, view.pace, (AHEAD, range), None) };
        let ahead = match ahead {
            Ok(ahead) => ahead,
            Err((why, out)) => {
                let why = format!("the read ahead of the plant {why}");
                plant.unwritten = Some(why.clone());
                (self.failure, self.halted) = (Some(why), out);
                return;
            }
        };
        if ahead != newest.image[plant.unit] {
            let why = "withheld: the plant's unit differs from the newest scan's image";
            plant.unwritten = Some(why.to_owned());
            return;
        }
        let begun = view.pace.now();
        // SAFETY: as above; the read ahead of the plant ended.
        let written =
            unsafe { command(disk, arena, view.pace, (PLANT, range), Some(&plant.bytes())) };
        match written {
            Ok(_) => plant.written = Some((begun, view.pace.now())),
            Err((why, out)) => {
                let why = format!("the plant's write {why}");
                plant.unwritten = Some(why.clone());
                (self.failure, self.halted) = (Some(why), out);
            }
        }
    }

    /// Watches the region through the view's window behind a fence that started at `fence.start` and ended at
    /// `fence.end`. The first scan starts at once. Each later scan waits for the first slot that has not passed,
    /// and is credited to the slot its own start falls on, so a slot that passed during a wait or during the
    /// preparation of a scan's ranges is credited to no scan. Each planned slot that no scan is credited to is
    /// recorded as missed, once; behind a failed read, which halts the scans, those are the slots that passed
    /// ahead of that scan's start. The watch lasts to the window's end, which lies behind the last slot where the
    /// interval does not divide the window, and the window's last image is then saved as a file of its own.
    ///
    /// The window bounds a scan's start and not when its bytes were read. With F the fence's end and W the
    /// window, a scan is taken only where `0 <= start - F <= W`: a start at the window's end is admitted, and a
    /// start behind it submits no read, leaves the remaining slots missed, and, where the window has no image,
    /// fails the trial. A scan that starts inside the window can end behind it, and its row holds both times. A
    /// change that persists behind the last admitted scan belongs to the closing comparison, which reads the
    /// region against the window's last image. Where the interval divides the window the last slot is planned at
    /// the window's end, so on a clock that wakes behind its target that slot reads as missed. The last admitted
    /// scan still sees a change of the window's last interval that came ahead of its read of the block. A change
    /// to a block behind that scan's read of it is found by the closing comparison alone, where that comparison
    /// is taken and reads bytes other than the saved image's, and a trial with no closing scan is counted apart
    /// as unclosed.
    ///
    /// A control's view holds its plant, and the watch writes it once ([`planted`](Self::planted)): behind a
    /// scan, so never ahead of the first, and ahead of the first slot that has not passed, where the plant is
    /// due ahead of that slot. It waits for the plant's seeded time, or plants at once where a scan ran over
    /// that time. A window that ends ahead of the plant, or in which no scan follows it, leaves a control whose
    /// scans did not show its plant. Behind a plant that the scans showed, every later pair of scans is compared
    /// as the first pairs are, so a unit beside the plant's that differs is read as the landing it is. A plant
    /// that failed ends the watch as a failed scan does.
    ///
    /// # Safety
    ///
    /// As for [`scan`](Self::scan), with a returned `halted` as the failed read.
    pub(super) unsafe fn watch<D: Disk>(
        disk: &mut D,
        arena: &BufferArena<TestPlatform>,
        view: &View<'_>,
        fence: std::ops::Range<u64>,
    ) -> Self {
        let plant = view.plant.map(|(unit, due, nonce)| Plant {
            due,
            unit: unit as usize,
            stamp: Stamp {
                form: Form::Plant,
                nonce,
                trial: view.trial,
                sequence: 0,
                block: (view.region + unit * u64::from(UNIT)) / BLOCK as u64,
            },
            written: None,
            unwritten: None,
            shown: false,
        });
        let mut scans = Self {
            plant,
            ..Self::default()
        };
        let behind = || view.pace.now().saturating_sub(fence.end);
        // `due` is the lowest planned slot that no scan is credited to and that is not recorded as missed.
        let (last, mut due) = (view.window / view.interval, 0);
        while due <= last {
            // SAFETY: the caller's contract is this function's, and the loop ends at the first failed scan.
            let scanned = unsafe { scans.scan(disk, arena, view, Some(fence.end)) };
            let slot = match scanned {
                Scanned::Taken(Some(slot)) => slot,
                // The slots that passed ahead of a failed scan's start are missed; the scans halt on its own.
                Scanned::Failed(Some(slot)) => {
                    scans.missed.extend(due..slot);
                    break;
                }
                _ => break,
            };
            scans.missed.extend(due..slot);
            due = slot + 1;
            // The first slot that has not passed, where one is left.
            let mut next = behind().div_ceil(view.interval).max(due);
            if next > last {
                break;
            }
            // A control's plant goes behind this scan and ahead of that slot, where it is due ahead of it: at
            // its seeded time, or at once where a scan ran over that time. The slots that pass while it is
            // written are missed as any other.
            let due_at = scans.plant.as_ref().and_then(|plant| {
                let open = plant.written.is_none() && plant.unwritten.is_none();
                (open && plant.due < next * view.interval).then_some(plant.due)
            });
            if let Some(due_at) = due_at {
                view.pace.until(fence.end + due_at);
                // SAFETY: the caller's contract is this function's, and the loop ends at a plant that failed.
                unsafe { scans.planted(disk, arena, view) };
                if scans.failure.is_some() {
                    break;
                }
                next = behind().div_ceil(view.interval).max(due);
                if next > last {
                    break;
                }
            }
            view.pace.until(fence.end + next * view.interval);
        }
        if !scans.halted {
            scans.missed.extend(due..=last);
            view.pace.until(fence.end + view.window);
        }
        let first = scans.scans.first();
        scans.blind = first.map(|scan| scan.end.saturating_sub(fence.start));
        match scans.newest.take() {
            Some(Imaged { scan, image, .. }) => {
                scans.last = Some((scan, view.images.save(view.trial, "last", &image)));
            }
            None if scans.failure.is_none() => {
                scans.failure = Some("the window passed ahead of the first scan".to_owned());
            }
            None => {}
        }
        scans
    }

    /// The case's last act on this trial: one more scan of the region against the trial's last image, read back
    /// from its file. The file is taken only where it is a regular file of the region's length whose SHA-256 is
    /// its scan's: bytes that changed in the file are no image of the region, and a difference from them is no
    /// landing. Returns what that closing scan showed, as scans of its own: the one scan, a landing where the
    /// region differs from the last image, or why the scan gave no image.
    ///
    /// # Safety
    ///
    /// As for [`scan`](Self::scan), with the returned `halted` as the failed read; no read of `self` failed.
    pub(super) unsafe fn again<D: Disk>(
        &self,
        disk: &mut D,
        arena: &BufferArena<TestPlatform>,
        view: &View<'_>,
    ) -> Self {
        let mut closing = Self::default();
        match self.read_back(view.region_bytes) {
            Ok((scan, bytes, file)) => {
                let units = bytes.chunks(UNIT as usize).map(<[u8]>::to_vec);
                let image: Vec<Vec<u8>> = units.collect();
                // The readback is freed ahead of the scan, so a closing scan keeps two images of the region in
                // memory, as a watch's scan does.
                drop(bytes);
                closing.newest = Some(Imaged {
                    scan,
                    image,
                    file: Some(file),
                });
                // SAFETY: the caller's contract is this function's.
                unsafe { closing.scan(disk, arena, view, None) };
                closing.newest = None;
            }
            Err(why) => {
                closing.failure = Some(why);
            }
        }
        closing
    }

    /// The trial's last scan with its image as its file holds it, and that file. The file is taken only where
    /// it is a regular file of `region_bytes` bytes whose SHA-256 is its scan's.
    ///
    /// # Errors
    ///
    /// In words, why the trial's last image does not read back: the window left none, the image was not saved,
    /// the file does not read or is no regular file of the region's length, or its SHA-256 is not its scan's.
    fn read_back(&self, region_bytes: u64) -> Result<(Scan, Vec<u8>, PathBuf), String> {
        let last = self.last.clone().ok_or("the window left none".to_owned());
        let read = last.and_then(|(scan, image)| {
            let file = image?;
            let whole = |file: &std::fs::Metadata| file.len() == region_bytes;
            let read = crate::bind::Mappings::read_bytes(&file, region_bytes, whole);
            let image = read.map_err(|error| match error.kind() {
                std::io::ErrorKind::InvalidData => {
                    "it is no regular file of the region's length".to_owned()
                }
                kind => format!("{kind:?}"),
            })?;
            let same = Sha256::digest(&image)[..] == scan.digest;
            let read = same.then_some((scan, image, file));
            read.ok_or("its SHA-256 is not its scan's".to_owned())
        });
        read.map_err(|why| format!("the trial's last image does not read back: {why}"))
    }

    /// The nonces of the stamps of the other keys' form and of the view's trial that the trial's last image
    /// holds, in ascending order: the runs whose writes of this trial the fencing side read from the region. The
    /// image is read from its file, taken as the closing scan takes it.
    ///
    /// # Errors
    ///
    /// In words: the errors of the image's reading back, an image that holds no such stamp, or one that holds
    /// the stamps of more runs than a word lists.
    pub(super) fn stamped(&self, view: &View<'_>) -> Result<Vec<u64>, String> {
        let (_, image, _) = self.read_back(view.region_bytes)?;
        let stamps = image.chunks(BLOCK).filter_map(|block| Stamp::at(block, 0));
        let of_trial = |stamp: &Stamp| stamp.form == Form::OtherKeys && stamp.trial == view.trial;
        let nonces: BTreeSet<u64> = stamps.filter(of_trial).map(|stamp| stamp.nonce).collect();
        match nonces.len() {
            0 => Err("the trial's last image holds no stamp of this form and trial".to_owned()),
            1..=HOLDERS_MOST => Ok(nonces.into_iter().collect()),
            more => Err(format!(
                "the trial's last image holds the stamps of {more} runs, more than a word lists"
            )),
        }
    }

    /// The counts of the trial's `TRIAL` line: the scans taken and the slots missed.
    pub(super) fn counts(&self) -> String {
        format!(" scans={} missed={}", self.scans.len(), self.missed.len())
    }

    /// The scans' part of a record line: every scan as one row, and in a control the plant and the first
    /// landing beside it.
    pub(super) fn json(&self) -> Value {
        let mut scans = json!({
            "columns": ["slot", "start", "end", "sha256"],
            "rows": self.scans.iter().map(Scan::json).collect::<Vec<_>>(),
            "missed": self.missed,
            "blind_ns": self.blind,
            "failure": self.failure,
            "last_image": self.last.as_ref().map(|(_, image)| saved(image)),
            "landing": self.landing.as_ref().map(Landing::json),
        });
        if let Some(plant) = &self.plant {
            scans["plant"] = plant.json();
            scans["beside"] = json!(self.beside.as_ref().map(Landing::json));
        }
        scans
    }
}

/// Runs one command of a control's plant through `disk` and waits for its terminal, with a turn of `pace`
/// ahead of each pick: the read of `range` under `token` where `bytes` is `None`, and else the write of `bytes`
/// to it. Returns the range's bytes as the command's buffer holds them behind its terminal.
///
/// # Errors
///
/// In words, how the command ended where it did not end with success, and whether it is still out: a command
/// with no terminal within the reader's bound of picks stays with the driver, and its buffer is kept out of
/// the arena's pools for the rest of the process.
///
/// # Safety
///
/// As for [`Scans::scan`], with a command that is still out as the failed read.
///
/// # Panics
///
/// When the arena lacks a free buffer of the range's length for the command.
unsafe fn command<D: Disk>(
    disk: &mut D,
    arena: &BufferArena<TestPlatform>,
    pace: &dyn Pace,
    (token, range): (CommandToken, DeviceRange),
    bytes: Option<&[u8]>,
) -> Result<Vec<u8>, (String, bool)> {
    let pool = match bytes {
        Some(_) => PoolKind::ReceiveWrite,
        None => PoolKind::ReadResponse,
    };
    let mut buffer = arena.acquire(pool).expect("a buffer for the plant");
    if let Some(bytes) = bytes {
        buffer.bytes_mut()[..bytes.len()].copy_from_slice(bytes);
    }
    let memory = buffer
        .range(range.byte_len())
        .expect("a buffer of the range's length");
    // SAFETY: the buffer stays held, with no view of it formed, until the command's terminal is picked below; a command that stays out keeps it for good, a refusal ends the obligation at once, and the caller's unwind duty covers an unwind.
    let submitted = unsafe {
        match bytes {
            Some(_) => disk.submit_write(token, range, memory),
            None => disk.submit_read(token, range, memory),
        }
    };
    if let Err(refusal) = submitted {
        return Err((format!("was refused: {refusal:?}"), false));
    }
    let mut done = Vec::with_capacity(1);
    for _ in 0..PICKS {
        if !done.is_empty() {
            break;
        }
        pace.turn();
        disk.pick_completions(&mut CompletionSink::new(&mut done, 1));
    }
    let Some(ended) = done.iter().find(|done| done.token == token) else {
        std::mem::forget(buffer);
        return Err(("had no terminal within its picks".to_owned(), true));
    };
    match ended.status.classify(range.byte_len()) {
        Classification::Success => Ok(buffer.bytes()[..range.byte_len() as usize].to_vec()),
        _ => Err((format!("ended with {:?}", ended.status), false)),
    }
}
