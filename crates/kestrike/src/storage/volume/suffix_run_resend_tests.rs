use super::super::super::super::device::sim::Omission;
use super::super::super::super::device::{BufferArena, CommandToken};
use super::*;

const RUN: usize = LONG_BLOCKS;
const PARTS: usize = 4;

type Sent = (Vec<CommandToken>, Vec<Vec<u8>>);

fn bytes_of(control: &SimControl, parts: &[CommandToken]) -> Vec<Vec<u8>> {
    let bytes = parts.iter().map(|part| control.submitted(*part));
    bytes.map(|bytes| bytes.expect("a pending part")).collect()
}

fn held_run<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
) -> (Device<'s, 'a>, Sent) {
    let mut dev = long_tenure(storage, buffers);
    storage.platform.ticks(&[Some(1)]);
    for slot in 0..RUN {
        assert_eq!(sealed_removal(storage, slot), slot as u64);
    }
    let parts = sent_parts(&mut dev);
    assert_eq!(
        (parts.len(), delta_commands(&dev.control)),
        (PARTS, quarters(DELTA))
    );
    let bytes = bytes_of(&dev.control, &parts);
    for part in &parts {
        dev.control.hold(*part);
    }
    for slot in RUN..RUN + 3 {
        sealed_removal(storage, slot);
    }
    (dev, (parts, bytes))
}

fn ticks(dev: &mut Device<'_, '_>, count: usize) {
    for _ in 0..count {
        tick(&mut dev.volume, &dev.control);
    }
}

fn again(dev: &mut Device<'_, '_>, before: &[CommandToken]) -> Option<Sent> {
    for _ in 0..8 {
        let sent = dev.control.long_parts().pop();
        if let Some(parts) =
            sent.filter(|parts| !before.contains(&parts[0]) && parts.len() == PARTS)
        {
            let bytes = bytes_of(&dev.control, &parts);
            return Some((parts, bytes));
        }
        tick(&mut dev.volume, &dev.control);
    }
    None
}

#[test]
fn a_command_of_16_blocks_goes_again_with_the_same_bytes_once_each_of_its_parts_posted_its_end() {
    let _region = super::super::sim_tests::regioned(64);
    let failed = DeviceStatus::Kernel(-5);
    let write_fault = DeviceStatus::Nvme(2 << 9 | 0x80 << 1);
    let faults = [
        Fault::Status(failed),
        Fault::Status(write_fault),
        Fault::LandedStatus(failed),
        Fault::Short { units: 3 },
        Fault::TornWrite { sectors: 9 },
    ];
    for (fault, bad) in faults
        .into_iter()
        .flat_map(|fault| (0..PARTS).map(move |bad| (fault, bad)))
    {
        let storage = storage(1);
        let buffers = long_arena();
        let (mut dev, (parts, first)) = held_run(&storage, &buffers);
        dev.control.fault(parts[bad], fault);
        for released in 0..PARTS {
            assert_eq!(
                (delta_commands(&dev.control), log_ends(&storage)),
                (quarters(DELTA), (19, 0)),
                "{fault:?} on part {bad}: {released} parts ended"
            );
            dev.control.release(parts[(bad + released) % PARTS]);
            if released + 1 < PARTS {
                ticks(&mut dev, 4);
            }
        }
        let (_, second) = again(&mut dev, &parts).expect("the command goes again");
        assert!(
            second == first,
            "{fault:?} on part {bad}: the bytes of the first attempt"
        );
        settle(&storage, &mut dev.volume, &dev.control);
        let mut sent = [quarters(DELTA), quarters(DELTA)].concat();
        sent.push((DELTA + RUN as u64, 3));
        assert_eq!(
            delta_commands(&dev.control),
            sent,
            "{fault:?} on part {bad}"
        );
        assert_eq!(log_ends(&storage), (19, 19), "{fault:?} on part {bad}");
        assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
    }
}

#[test]
fn a_command_of_16_blocks_never_goes_again_behind_an_end_that_deposes_the_owner_or_with_no_end() {
    let _region = super::super::sim_tests::regioned(64);
    let status = |code: u16| Fault::Status(DeviceStatus::Nvme(code << 1));
    let ends = [
        ("a reservation conflict", status(0x83)),
        ("a preempt's abort", status(0x1b)),
        ("no answer", Fault::Omit(Omission::Episode)),
    ];
    for (name, end) in ends {
        let storage = storage(1);
        let buffers = long_arena();
        let (mut dev, (parts, _)) = held_run(&storage, &buffers);
        dev.control.fault(parts[1], end);
        for part in &parts {
            dev.control.release(*part);
        }
        ticks(&mut dev, 64);
        assert_eq!(delta_commands(&dev.control), quarters(DELTA), "{name}");
        assert_eq!(
            log_ends(&storage),
            (19, 0),
            "{name}: no part of the command is durable"
        );
    }
}

#[test]
fn a_command_of_16_blocks_that_fails_past_its_retries_ends_the_metadata_with_each_attempt_whole() {
    let _region = super::super::sim_tests::regioned(64);
    let storage = storage(1);
    let buffers = long_arena();
    let (mut dev, (parts, first)) = held_run(&storage, &buffers);
    let retries = dev.volume.metadata.retries as usize;
    let mut attempt = parts;
    for sent in 1.. {
        dev.control.fault(
            attempt[sent % PARTS],
            Fault::Status(DeviceStatus::Kernel(-5)),
        );
        for part in &attempt {
            if sent == 1 {
                dev.control.release(*part);
            }
        }
        match again(&mut dev, &attempt) {
            Some((parts, bytes)) => {
                assert!(
                    bytes == first,
                    "attempt {} carries the first one's bytes",
                    sent + 1
                );
                attempt = parts;
            }
            None => {
                assert_eq!(sent, retries + 1, "one attempt and one for each retry");
                break;
            }
        }
    }
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed
    );
    let attempts = vec![quarters(DELTA); retries + 1].concat();
    assert_eq!(delta_commands(&dev.control), attempts);
    assert_eq!(log_ends(&storage), (19, 0));
}
