//! A short child write leaves the selected root readable through the device and its cursor ready for the same log entry.

use super::head_tests::no_alloc;
use super::{
    Edit, Error, Map, Mapping, Op, Page, PageChange, PageId, Pages, Place, Refused, Stored,
};
use crate::block_volume::format::BLOCK;
use crate::storage::device::sim::{
    Fault, Media, Mode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm, media, sim_over,
};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::arena;
use crate::storage::{
    BufferArena, CommandTable, DeviceRange, DeviceStatus, EngineBudget, Failure, PoolKind, Refusal,
    RefusalReason, SubmitRefusal, Terminal,
};

const PAYLOAD_PAGES: u64 = 256;
const DISK_PAGES: u64 = 2048;
/// The place of data page `page` of the drive: the address of its first byte, as an entry of the map names it.
fn place_of(page: u64) -> Place {
    Place(page * BLOCK as u64)
}

struct Drive<'a> {
    arena: &'a BufferArena<TestPlatform>,
    table: CommandTable<'a, SimDisk>,
    control: SimControl,
    ends: Vec<Terminal<'a>>,
    next: u64,
    fault: Option<(u64, Fault)>,
}

#[derive(Debug, Eq, PartialEq)]
enum DriveError {
    Range,
    Refused(Refusal),
    Failed(DeviceStatus, Failure),
    MissingEnd,
    WrongEnd,
}

impl<'a> Drive<'a> {
    fn new(arena: &'a BufferArena<TestPlatform>) -> Self {
        Self::attach(arena, media(DISK_PAGES * BLOCK as u64), PAYLOAD_PAGES)
    }

    fn restart(&self) -> Self {
        Self::attach(self.arena, self.control.shared_media(), self.next)
    }

    fn attach(arena: &'a BufferArena<TestPlatform>, media: Media, next: u64) -> Self {
        let (disk, control) = sim_over(
            SimConfig {
                seed: 1,
                capacity: DISK_PAGES * BLOCK as u64,
                queue_depth: 2,
                max_transfer: BLOCK as u32,
                form: StatusForm::Kernel,
                mode: Mode::Direct,
                script: SCRIPT,
            },
            media,
        );
        let table = CommandTable::new(disk, arena, 1, &mut EngineBudget::unlimited())
            .map_err(|(error, _)| error)
            .unwrap();
        Self {
            arena,
            table,
            control,
            ends: Vec::with_capacity(1),
            next,
            fault: None,
        }
    }

    fn io(&mut self, page: u64, write: Option<&Page>) -> Result<Terminal<'a>, DriveError> {
        if page >= DISK_PAGES {
            return Err(DriveError::Range);
        }
        let range = DeviceRange::new(page * BLOCK as u64, BLOCK as u32).unwrap();
        let mut buffer = self.arena.acquire(PoolKind::Maintenance).unwrap();
        let token = match write {
            Some(bytes) => {
                buffer.bytes_mut()[..BLOCK].copy_from_slice(bytes);
                self.table.submit_write(buffer, range)
            }
            None => self.table.submit_read(buffer, range),
        }
        .map_err(|rejected| DriveError::Refused(rejected.refusal))?;
        if self.fault.is_some_and(|(id, _)| id == page) {
            self.control.fault(token, self.fault.take().unwrap().1);
        }
        self.control.post(token);
        self.table.poll(&mut self.ends);
        let end = self.ends.pop().ok_or(DriveError::MissingEnd)?;
        if end.token() != token {
            return Err(DriveError::WrongEnd);
        }
        match end {
            Terminal::Failed {
                status, failure, ..
            } => Err(DriveError::Failed(status, failure)),
            _ => Ok(end),
        }
    }

    fn store(&mut self, page: u64, bytes: &Page) -> Result<(), DriveError> {
        match self.io(page, Some(bytes))? {
            Terminal::Written { .. } => Ok(()),
            _ => Err(DriveError::WrongEnd),
        }
    }

    fn load(&mut self, page: u64, out: &mut Page) -> Result<(), DriveError> {
        match self.io(page, None)? {
            Terminal::Read { done, .. } => {
                out.copy_from_slice(done.bytes());
                Ok(())
            }
            _ => Err(DriveError::WrongEnd),
        }
    }

    fn data(&mut self, mapping: Option<Mapping>) -> Page {
        let mut bytes = [0; BLOCK];
        if let Some(entry) = mapping {
            self.load(entry.stored.place.0 / BLOCK as u64, &mut bytes)
                .unwrap();
        }
        bytes
    }
}

impl Pages for Drive<'_> {
    type Fault = DriveError;

    fn write_page(&mut self, page: &Page) -> Result<PageId, Self::Fault> {
        let id = PageId::new(self.next).unwrap();
        // A failed command can have moved bytes, so its page remains reserved for this run.
        self.next += 1;
        self.store(id.get(), page)?;
        Ok(id)
    }

    fn read_page(&mut self, id: PageId, page: &mut Page) -> Result<(), Self::Fault> {
        if id.get() < PAYLOAD_PAGES {
            return Err(DriveError::Range);
        }
        self.load(id.get(), page)
    }
}

#[test]
fn a_short_child_write_leaves_the_selected_head_whole() {
    let arena = arena();
    let mut drive = Drive::new(&arena);
    let mut map = Map::open(26_128, Op(0), None, 0).unwrap();
    let first = 26_096;
    let group: [Stored; 32] = std::array::from_fn(|i| Stored {
        place: place_of(i as u64),
        word: 7 + i as u32,
    });
    for i in 0..32 {
        drive.store(i, &[i as u8 + 1; BLOCK]).unwrap();
    }
    let before = drive.next;
    for edit in [
        Edit::Write(first, 0, &[]),
        Edit::Discard(first, 33),
        Edit::Discard(u64::MAX, 1),
        Edit::Write(first + 1, 0, &group),
    ] {
        assert_eq!(
            map.apply(&mut drive, Op(1), edit),
            Err(Error::Refused(Refused::Span))
        );
    }
    assert_eq!(drive.next, before);
    let applied = no_alloc(|| map.apply(&mut drive, Op(1), Edit::Write(first, 0, &group))).unwrap();
    let added: [PageChange; 5] = std::array::from_fn(|i| PageChange {
        old: None,
        new: PageId::new(before + i as u64),
    });
    assert_eq!(applied.page_changes(), &added);
    assert!(applied.retired.is_empty());
    let root = map.map_root();
    assert_eq!(root, PageId::new(before + 4));
    assert_eq!(
        map.apply(&mut drive, Op(1), Edit::Discard(first, 1)),
        Err(Error::Refused(Refused::Order))
    );
    map.apply(&mut drive, Op(2), Edit::Pass).unwrap();
    for child in [0, 1] {
        let start = drive.next;
        drive.fault = Some((start + child, Fault::Short { units: 0 }));
        assert_eq!(
            map.apply(&mut drive, Op(3), Edit::Discard(first + 1, 1)),
            Err(Error::Io(DriveError::Failed(
                DeviceStatus::Kernel(0),
                Failure::Short { transferred: 0 }
            )))
        );
        assert_eq!(drive.next, start + child + 1);
        assert_eq!((map.map_root(), map.written()), (root, 32));
    }
    let mut drive = drive.restart();
    let mut replay = Map::open(26_128, Op(2), root, 32).unwrap();
    for checked in [&map, &replay] {
        for (i, stored) in group.into_iter().enumerate() {
            let read = no_alloc(|| checked.read(&mut drive, first + i as u64)).unwrap();
            assert_eq!(
                read,
                Some(Mapping {
                    stored,
                    birth: Op(1),
                    view: 0
                })
            );
            assert_eq!(drive.data(read), [i as u8 + 1; BLOCK]);
        }
    }
    let retried = map
        .apply(&mut drive, Op(3), Edit::Discard(first + 1, 1))
        .unwrap();
    assert_eq!(retried.retired, &[place_of(1)]);
    assert_eq!(map.written(), 31);
    let gone = replay
        .apply(&mut drive, Op(3), Edit::Discard(first, 32))
        .unwrap();
    assert_eq!(
        gone.page_changes(),
        &added.map(|entry| PageChange {
            old: entry.new,
            new: None
        })
    );
    assert!(gone.retired.iter().copied().eq((0..32).map(place_of)));
    assert_eq!((replay.map_root(), replay.written()), (None, 0));
    let hole = replay.read(&mut drive, first).unwrap();
    assert_eq!(hole, None);
    assert_eq!(drive.data(hole), [0; BLOCK]);
    drive.control.set_gone();
    assert_eq!(
        map.read(&mut drive, first),
        Err(Error::Io(DriveError::Refused(Refusal::Device(
            SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None
            }
        ))))
    );
    assert_eq!(
        map.read(&mut drive, first),
        Err(Error::Io(DriveError::Refused(Refusal::DeviceLost)))
    );
}
