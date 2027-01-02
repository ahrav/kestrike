use std::ptr::NonNull;

use super::super::super::ledger::EngineBudget;
use super::super::disk::{CommandToken, Disk};
use super::super::geometry::DeviceRange;
use super::super::shape::AttachShape;
use super::super::{DmaRange, PoolKind, RefusalReason};
use super::attach_tests::stop;
use super::disk::SpdkDisk;
use super::disk_tests::{SCRIPT, Scripted, facts};
use super::limits::NamespaceFacts;
use super::native::Pointers;
use super::pairs_tests::limits_of;
use super::staging::LIST_PIECES;
use crate::bind::DeviceKind;
use crate::native::{Environment, registration_tests};
use crate::storage::config::StorageConfig;
use crate::storage::owner_fixture::LENT;
use crate::storage::record::header_bytes;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{TICK, close_and_release, facts_for, open_polled, pools_with};
use crate::storage::writable_tests::{bytes, frames, reserve, wide_config, wide_from};
use crate::storage::{IO_UNIT, ReservationLimits, ServingAuthority, Volume, WorkBudget};

/// A controller with no scatter-gather list, as each NVMe drive and volume of AWS identifies itself.
const PAGES: Pointers = Pointers {
    sgl: false,
    sges: 0,
    page: IO_UNIT as u32,
};
const BODY: usize = 253_888;
const CHUNK: u64 = 8192;

/// What one fill of [`BODY`] bytes, offered as its frames lie, sent to the scripted driver.
struct Sent {
    lists: u64,
    copied: u64,
    /// The payload bytes that the fill copied out of its packets ahead of a write.
    staged: usize,
    /// The first sector and the count of sectors of each write command, in call order.
    commands: Vec<(u64, u32)>,
    /// The bytes that the pieces of each listed command name, in call order.
    gathered: Vec<Vec<u8>>,
    payload: Vec<u8>,
}

fn filled(address: &str, kind: DeviceKind, pointers: Pointers) -> Sent {
    let row = AttachShape::facts(kind);
    let env = Environment::detached();
    let arena = pools_with(
        TestPlatform::heap(4096),
        (40, row.transfer),
        (4, row.transfer),
        16_384,
        2,
    );
    let mut registration = registration_tests::ready(&env, &arena);
    let mut config = StorageConfig {
        body_cap: BODY,
        ..wide_config(8, 256)
    };
    config.volume.write_join = row.write_join;
    let storage = wide_from(2, &config);
    SCRIPT.take();
    SCRIPT.with_borrow_mut(|script| script.pointers = Some(pointers));
    let limits = NamespaceFacts {
        max_transfer: row.transfer,
        ..facts()
    }
    .limits(8)
    .unwrap();
    let mut disk = SpdkDisk::<Scripted>::scripted_leased(address, limits, &mut registration);
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(16_384).unwrap());
    drop(probe);
    let geometry = disk.geometry();
    disk.set_facts_as(kind, facts_for(geometry.capacity, geometry.max_transfer));
    let mut volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        ServingAuthority::fixture_limits(ReservationLimits::new(2, 2, 10, 10).unwrap()),
        8,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .unwrap();
    open_polled(&mut volume, 64);

    let payload = bytes(BODY, 7);
    let mut fill = reserve(&storage, &[7; 32], 0, BODY).unwrap();
    let first = fill
        .lends(&volume)
        .expect("the volume's segment holds two chunks");
    let (before, seen) = (
        volume.report(),
        SCRIPT.with_borrow(|script| (script.submits.len(), script.gathered.len())),
    );
    let (packets, pieces) = frames(&arena, &payload, first, 0xEE);
    let stated: Vec<u32> = pieces.iter().map(|(_, checksum)| *checksum).collect();
    let staged = LENT.get().0;
    let (mut offered, mut again, mut lent) = (pieces.into_iter(), None, 0);
    let mut out = Vec::with_capacity(16);
    let ample = || WorkBudget::with_io(0, usize::MAX, usize::MAX);
    for round in 0.. {
        assert!(round < 64, "the fill takes the offer");
        let mut offer = again.take().into_iter().chain(offered.by_ref());
        match fill.lend_offer(&mut volume, &mut offer, &mut ample()) {
            Ok(_) => break,
            Err((taken, piece, _)) => {
                lent += taken;
                again = Some((piece, stated[lent]));
            }
        }
        volume.poll_storage(0, &mut out);
        out.clear();
    }
    let mut at = 0;
    for checksum in stated {
        assert!(fill.verified(at, checksum), "the piece at {at}");
        at += if at == 0 { first as u64 } else { CHUNK };
    }
    for round in 0.. {
        assert!(round < 64, "the fill's writes end");
        let _ = fill.receive(&mut volume, &[], &mut ample());
        volume.poll_storage(0, &mut out);
        out.clear();
        let progress = fill.progress(&volume);
        assert!(!progress.failed, "every write succeeds");
        if progress.is_ready() {
            break;
        }
    }
    let after = volume.report();
    let (commands, gathered) = SCRIPT.with_borrow(|script| {
        let commands = (script.submits[seen.0..].iter())
            .map(|submitted| (submitted.lba, submitted.count))
            .collect();
        (commands, script.gathered[seen.1..].to_vec())
    });
    fill.abort();
    drop(packets);
    let (_, disk) = close_and_release(
        volume,
        |polls| polls < 64,
        |volume| {
            volume.poll_storage(0, &mut out);
            out.clear();
        },
    );
    stop(disk, registration);
    Sent {
        lists: after.write_lists - before.write_lists,
        copied: after.write_lists_copied - before.write_lists_copied,
        staged: LENT.get().0 - staged,
        commands,
        gathered,
        payload,
    }
}

#[test]
fn a_put_on_a_local_drive_without_sgl_leaves_as_lists_and_copies_no_payload() {
    let sent = filled("scripted:page-list-nvme", DeviceKind::Nvme, PAGES);
    assert_eq!((sent.lists, sent.copied, sent.staged), (2, 0, 0));
    let sectors: Vec<u32> = sent.commands.iter().map(|command| command.1).collect();
    let lengths: Vec<u32> = (sent.gathered.iter())
        .map(|bytes| (bytes.len() / 512) as u32)
        .collect();
    assert_eq!(
        sectors, lengths,
        "each write of the record is one native call over the pieces of its whole range"
    );
    let mut ordered: Vec<_> = sent.commands.iter().zip(&sent.gathered).collect();
    ordered.sort_unstable_by_key(|(command, _)| command.0);
    let record: Vec<u8> = (ordered.iter())
        .flat_map(|(_, bytes)| bytes.iter().copied())
        .collect();
    let header = header_bytes(BODY as u64, CHUNK) as usize;
    assert!(
        record[header..header + BODY] == sent.payload,
        "the listed pieces hold the payload in the record's order"
    );
    assert!(record[header + BODY..].iter().all(|&byte| byte == 0));
}

#[test]
fn a_put_on_a_controller_of_a_larger_page_copies_each_run() {
    let larger = Pointers {
        page: 2 * IO_UNIT as u32,
        ..PAGES
    };
    let sent = filled("scripted:page-list-larger", DeviceKind::Nvme, larger);
    assert_eq!((sent.lists, sent.copied), (0, 2));
    assert_eq!((sent.commands.len(), sent.gathered.len()), (2, 0));
}

/// The header of 236 bytes and the payload fill 31 chunks and 172 bytes. A command's list holds 31 pieces, so the fill
/// copies the 172 bytes of the last one.
#[test]
fn a_put_on_an_ebs_volume_without_sgl_leaves_as_one_list_and_copies_the_piece_past_it_alone() {
    let sent = filled("scripted:page-list-ebs", DeviceKind::Ebs, PAGES);
    assert_eq!((sent.lists, sent.copied, sent.staged), (1, 0, 172));
    let header = header_bytes(BODY as u64, CHUNK) as usize;
    let sectors = ((header + BODY).next_multiple_of(IO_UNIT) / 512) as u32;
    let counts: Vec<u32> = sent.commands.iter().map(|command| command.1).collect();
    assert_eq!(counts, [sectors], "the record leaves in one write command");
    let lengths: Vec<usize> = sent
        .gathered
        .iter()
        .map(|bytes| bytes.len() / 512)
        .collect();
    assert_eq!(
        lengths,
        [sectors as usize],
        "the command is one native call over the pieces of the record's whole range"
    );
    let record = &sent.gathered[0];
    assert!(
        record[header..header + BODY] == sent.payload,
        "the listed pieces hold the payload in the record's order"
    );
    assert!(record[header + BODY..].iter().all(|&byte| byte == 0));
}

/// The most pieces of a list fill the greatest transfer of a local drive: a part of a page, 31 pages and the rest of a
/// page. The page list then holds 33 entries, one in the command and 32 in the tracker's list, which has room for 503.
#[test]
fn a_controller_without_sgl_takes_a_list_of_the_most_pieces_as_one_command_and_refuses_an_edge_inside_a_page()
 {
    let mut memory = vec![0u8; 68 * IO_UNIT];
    let skew = memory.as_ptr().align_offset(IO_UNIT);
    let pages = &mut memory[skew..skew + 66 * IO_UNIT];
    for (page, bytes) in pages.chunks_mut(IO_UNIT).enumerate() {
        bytes.fill(page as u8);
    }
    SCRIPT.take();
    SCRIPT.with_borrow_mut(|script| script.pointers = Some(PAGES));
    let mut disk =
        SpdkDisk::<Scripted>::scripted_pairs("scripted:page-list-most", limits_of(8, 10, 1), 1);
    let len = u32::try_from(pages.len()).unwrap();
    disk.mark_verified(DmaRange::new(NonNull::from(&mut *pages).cast(), 0, len));
    let base = NonNull::new(pages.as_mut_ptr()).unwrap();
    // SAFETY: each piece the case builds lies inside the 66 pages.
    let piece = |at: usize, len: usize| DmaRange::new(unsafe { base.add(at) }, at, len as u32);
    let last = LIST_PIECES - 1;
    let whole: Vec<DmaRange> = (0..LIST_PIECES)
        .map(|nth| match nth {
            0 => piece(IO_UNIT - 512, 512),
            _ if nth == last => piece(2 * nth * IO_UNIT, IO_UNIT - 512),
            _ => piece(2 * nth * IO_UNIT, IO_UNIT),
        })
        .collect();
    let transfer = 32 * IO_UNIT as u32;
    let device = DeviceRange::new(0, transfer).unwrap();
    let mut submit = |token: u64, pieces: &[DmaRange]| {
        // SAFETY: `memory` keeps the pages mapped, and the case leaves them unchanged through completion.
        unsafe { disk.submit_write_list(CommandToken::from_raw(token), device, pieces) }
            .map_err(|refusal| refusal.reason)
    };
    assert_eq!(submit(1, &whole), Ok(()));
    let mut inside = whole.clone();
    inside[4] = piece(2 * 4 * IO_UNIT + 512, IO_UNIT - 512);
    inside[last] = piece(2 * last * IO_UNIT, IO_UNIT);
    assert_eq!(
        submit(2, &inside),
        Err(RefusalReason::InvalidRange),
        "a piece that starts inside a page"
    );
    SCRIPT.with_borrow(|script| {
        let commands: Vec<_> = (script.submits.iter())
            .map(|submitted| (submitted.write, submitted.lba, submitted.count))
            .collect();
        assert_eq!(commands, [(true, 0, transfer / 512)]);
        assert_eq!(script.gathered.len(), 1);
        assert_eq!(script.gathered[0].len(), transfer as usize);
    });
}
