use std::sync::atomic::AtomicBool;

use super::HostGate;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::report::RecoveryStatus;
use crate::host::Exit;
use crate::host::fencer::Fencer;
use crate::host::fencer_tests::{Driving, commands, connected, shared_table};
use crate::host::recover::{Role, Sources, Tenure, recover};
use crate::host::recover_tests::{fresh_own, inputs, reached_over, tenure};
use crate::host::serve::tests::{Wire, endpoint, inline, release, turns, unread};
use crate::host::serve::{Attachment, Custody, Endpoint, Served, bring_up, serve, start_up};
use crate::net::owner_tests::OWNER;
use crate::storage::device::sim::{
    Mode, SCRIPT, SimConfig, SimControl, StatusForm, media, sim_attached,
};
use crate::storage::gate_fixture::{Control, Reserving, ZeroClock, reserving_as};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store_tests::client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{MEDIA, TICK, facts_for, pools_with};
use crate::storage::warm_sim::storage_changed;
use crate::storage::{
    AtomicsRefusal, AttachError, AttachShape, BufferArena, DeriveRefusal, DeviceGeometryError,
    Disk, EngineBudget, MetadataOutcome, Operation, Readiness, ShapeMember, ShapeRefusal, Storage,
    TableError,
};

const EBS: AttachShape = AttachShape::EBS;

/// The record chunk length of the gate cases' storage.
const CHUNK: u32 = 8192;

fn selected(granted: u32) -> AttachShape {
    AttachShape::select(granted, CHUNK).expect("a grant whose buffer holds the chunk")
}

fn device(registry: &Control, queue_depth: u32, max_transfer: u32) -> (Reserving, SimControl) {
    let config = SimConfig {
        seed: 7,
        capacity: MEDIA,
        queue_depth,
        max_transfer,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim_attached(config, media(MEDIA), facts_for(MEDIA, max_transfer));
    (reserving_as(disk, registry, fresh_own(), 1), control)
}

fn arena(read_len: u32, receive_len: u32) -> BufferArena<TestPlatform> {
    let platform = TestPlatform::heap(4096);
    pools_with(platform, (16, read_len), (9, receive_len), 4096, 2)
}

fn storage_of(shape: AttachShape) -> Storage<TestPlatform> {
    storage_changed(|config| {
        let volume = &mut config.volume;
        (volume.read_ops, volume.read_commands) = (shape.read_ops, shape.read_commands);
        (volume.read_ahead, volume.metadata_commands) = (shape.read_ahead, shape.metadata_commands);
        volume.write_join = shape.write_join;
    })
}

fn attachment(storage: &Storage<TestPlatform>, depth: u16) -> Attachment<'_, TestPlatform> {
    Attachment {
        storage,
        clock: ScriptedClock::trusted(),
        depth,
        tick: TICK,
    }
}

fn acquired<'a>(
    gate: &HostGate,
    disk: Reserving,
    arena: &'a BufferArena<TestPlatform>,
    clock: &'a Driving,
) -> Tenure<'a, TestPlatform, Reserving> {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    let log = fresh_tests::Log::default();
    let mut local = fresh_tests::records(&log);
    let limits = disk.reservation_limits().expect("a reserving driver");
    let fencer = Fencer::new(gate, connected(disk, fresh_own()), limits, arena, clock);
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    tenure(recover(
        gate,
        (Role::Fresh, reached_over(&store)),
        (&inputs(), &[]),
        Sources {
            client: &mut client(&store),
            local: &mut local,
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        Box::new(ZeroClock),
        (&mut attempts, 0),
    ))
}

fn carried(shape: AttachShape, granted: u32) {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(shape.table_depth), granted);
    let arena = arena(shape.buffer_bytes, shape.buffer_bytes);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    assert_eq!(commands(&registry), ["register", "acquire", "report"]);

    let storage = storage_of(shape);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let owner = inline(|| {
        bring_up(
            &gate,
            tenure,
            attachment(&storage, shape.table_depth),
            endpoint(&wire, &receive),
            &mut budget,
            None,
            turns(&control),
            unread(&crate::host::link::Link::default()),
        )
    })
    .unwrap_or_else(|unbrought| panic!("the bring-up ended {:?}", unbrought.exit));
    assert_eq!(
        (owner.readiness(), owner.volume_metadata_outcome()),
        (Readiness::Live, MetadataOutcome::Open)
    );

    let stop = AtomicBool::new(true);
    let served = serve(
        &gate,
        owner,
        &stop,
        turns(&control),
        |_, _| None,
        &mut std::io::sink(),
        u64::MAX,
    );
    let Served::Ended { exit, .. } = served else {
        panic!("the teardown kept the owner");
    };
    assert_eq!(exit, Exit::Stopped);
}

#[test]
fn the_serving_gate_carries_an_ebs_shaped_composition_from_its_fencer_to_its_teardown() {
    carried(EBS, EBS.buffer_bytes);
}

#[test]
fn the_serving_gate_carries_the_composition_a_131_072_grant_selects_from_its_fencer_to_its_teardown()
 {
    carried(selected(131_072), 131_072);
}

fn runs_with_the_bounds(shape: AttachShape, granted: u32) {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(shape.table_depth), granted);
    let arena = arena(shape.buffer_bytes, shape.buffer_bytes);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let storage = storage_of(shape);
    let wire = Wire::new();
    let receive = wire.pool();
    // Nine request slots exceed the eight read operations, so the owner's start refuses and returns the volume.
    let refusing = Endpoint {
        config: crate::net::OwnerConfig {
            request_slots: 9,
            ..OWNER
        },
        ..endpoint(&wire, &receive)
    };
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, shape.table_depth),
        refusing,
        &mut EngineBudget::new(1 << 26),
        None,
    );
    let Err(unbrought) = started else {
        panic!("nine request slots started over eight read operations");
    };
    let Exit::Fault(text) = &unbrought.exit else {
        panic!("the start ended {:?}", unbrought.exit);
    };
    assert!(
        text.starts_with("owner start: Capacity { slots: 9, read_ops: 8"),
        "{text}"
    );
    let Custody::Volume { volume, .. } = &unbrought.custody else {
        panic!("a refused owner start returns the volume");
    };
    assert_eq!(volume.table_report().depth, shape.table_depth);
    assert_eq!(volume.write_share(), 5);
    assert_eq!(volume.segment_len(), shape.buffer_bytes as usize);
    let read = volume.read_shape();
    assert_eq!(
        (read.read_ops, read.read_ahead, read.response_buffer_len),
        (8, shape.read_ahead, shape.buffer_bytes)
    );
    assert_eq!(read.max_transfer, granted);
    assert_eq!(
        read.read_windows * read.chunk_len,
        shape.buffer_bytes,
        "one read command spans a whole buffer"
    );
    drop(release(unbrought.custody, &control));
}

#[test]
fn an_attach_under_the_serving_gate_runs_with_the_ebs_bounds() {
    runs_with_the_bounds(EBS, 262_144);
}

#[test]
fn an_attach_under_the_serving_gate_at_a_131_072_grant_runs_with_the_selected_bounds() {
    runs_with_the_bounds(selected(131_072), 131_072);
}

fn refused_before_the_attach(
    shape: AttachShape,
    (queue_depth, max_transfer): (u32, u32),
    refusal: ShapeRefusal,
) {
    let gate = HostGate::serving();
    let arena = arena(shape.buffer_bytes, shape.buffer_bytes);
    let storage = storage_of(shape);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);

    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, queue_depth, max_transfer);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let issued = |control: &SimControl| {
        control.accepted(Operation::Read) + control.accepted(Operation::Write)
    };
    let (sequence, medium) = (commands(&registry), issued(&control));
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, shape.table_depth),
        endpoint(&wire, &receive),
        &mut budget,
        None,
    );
    let Err(unbrought) = started else {
        panic!("the bring-up started over a device that cannot grant the shape");
    };
    assert_eq!(
        unbrought.exit,
        Exit::Fault(format!("attach shape: {refusal:?}"))
    );
    assert!(
        matches!(unbrought.custody, Custody::Driver { .. }),
        "the driver comes back"
    );
    assert_eq!(
        (commands(&registry), issued(&control)),
        (sequence, medium),
        "no device command after the sequence's"
    );
    assert_eq!(budget.used(), 0);
    assert!(!storage.is_issued());
    drop(release(unbrought.custody, &control));

    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(shape.table_depth), shape.buffer_bytes);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, shape.table_depth),
        endpoint(&wire, &receive),
        &mut budget,
        None,
    );
    let owner = started.unwrap_or_else(|unbrought| {
        panic!(
            "the refused storage ended {:?} over a granting device",
            unbrought.exit
        )
    });
    drop(release(Custody::Owner(Box::new(owner)), &control));
}

#[test]
fn a_device_whose_queue_grants_fewer_commands_than_the_table_is_refused_before_the_attach() {
    let refusal = ShapeRefusal::Table(TableError::DepthExceedsDevice {
        depth: 16,
        queue_depth: 15,
    });
    refused_before_the_attach(EBS, (15, 262_144), refusal);
}

#[test]
fn a_device_whose_queue_grants_fewer_commands_than_the_selected_table_is_refused_before_the_attach()
{
    let refusal = ShapeRefusal::Table(TableError::DepthExceedsDevice {
        depth: 24,
        queue_depth: 20,
    });
    refused_before_the_attach(selected(131_072), (20, 131_072), refusal);
}

#[test]
fn a_grant_whose_buffer_is_below_the_record_chunk_is_refused_before_the_attach() {
    let refusal = ShapeRefusal::HeaderFit {
        granted: 4096,
        chunk: CHUNK,
    };
    refused_before_the_attach(EBS, (16, 4096), refusal);
}

#[test]
fn a_largest_transfer_below_one_unit_is_refused_as_the_geometry_s_ahead_of_the_header_fit() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, 16, 4095);
    let (storage, arena) = (storage_of(EBS), arena(262_144, 262_144));
    assert_eq!(
        HostGate::serving().admit(&storage, &arena, &disk, 16),
        Err(ShapeRefusal::Table(TableError::Geometry(
            DeviceGeometryError::ZeroMaxTransfer { max_transfer: 4095 }
        )))
    );
}

#[test]
fn a_grant_selects_the_ebs_shape_at_262_144_and_above_and_a_power_of_two_buffer_below_it() {
    for granted in [262_144, 266_240, 1 << 20] {
        assert_eq!(AttachShape::select(granted, CHUNK), Ok(EBS), "{granted}");
    }
    let at = |granted| AttachShape::select(granted, CHUNK).map(|shape| shape.buffer_bytes);
    for (granted, buffer) in [
        (258_048, 131_072),
        (196_608, 131_072),
        (131_072, 131_072),
        (126_976, 65_536),
        (65_536, 65_536),
        (8192, 8192),
    ] {
        assert_eq!(at(granted), Ok(buffer), "{granted}");
    }
    assert_eq!(
        AttachShape::select(196_608, CHUNK),
        AttachShape::select(131_072, CHUNK)
    );
    assert_eq!(
        selected(131_072),
        AttachShape {
            read_ops: 8,
            read_commands: 16,
            read_ahead: 1,
            buffer_bytes: 131_072,
            table_depth: 24,
            metadata_commands: 1,
            write_join: 0,
        }
    );
    for granted in [0, 4096] {
        assert_eq!(
            AttachShape::select(granted, CHUNK),
            Err(ShapeRefusal::HeaderFit {
                granted,
                chunk: CHUNK
            })
        );
    }
}

#[test]
fn the_serving_gate_admits_the_composition_a_196_608_grant_selects() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, 24, 196_608);
    let shape = selected(131_072);
    let (storage, arena) = (storage_of(shape), arena(131_072, 131_072));
    assert_eq!(
        HostGate::serving().admit(&storage, &arena, &disk, shape.table_depth),
        Ok(())
    );
}

#[test]
fn a_device_whose_atomic_unit_exceeds_its_command_is_refused_at_the_volume_attach_with_the_driver_back()
 {
    let _unit = crate::storage::volume_fixture::Unit::hold(16_384);
    let gate = HostGate::serving();
    let shape = selected(8192);
    let (arena, storage) = (arena(8192, 8192), storage_of(shape));
    let wire = Wire::new();
    let receive = wire.pool();
    let registry = shared_table(Vec::new());
    let (disk, control) = device(&registry, u32::from(shape.table_depth), 8192);
    let clock = Driving::new(&control, []);
    let tenure = acquired(&gate, disk, &arena, &clock);
    let started = start_up(
        &gate,
        tenure,
        attachment(&storage, shape.table_depth),
        endpoint(&wire, &receive),
        &mut EngineBudget::new(1 << 26),
        None,
    );
    let Err(unbrought) = started else {
        panic!("a unit of 16,384 bytes attached over commands of 8,192");
    };
    assert_eq!(
        unbrought.exit,
        Exit::Fault(format!(
            "volume attach: {:?}",
            AttachError::Profile(DeriveRefusal::Atomics(AtomicsRefusal::UnitExceedsCommand {
                unit_bytes: 16_384,
                command: 8192,
            }))
        ))
    );
    assert!(
        matches!(unbrought.custody, Custody::Driver { .. }),
        "the driver comes back"
    );
    assert!(!storage.is_issued());
    drop(release(unbrought.custody, &control));
}

fn refuses_each_input_that_departs(shape: AttachShape, granted: u32) {
    let gate = HostGate::serving();
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, u32::from(shape.table_depth), granted);
    let buffer = shape.buffer_bytes;
    let (storage, arena, depth) = (storage_of(shape), arena(buffer, buffer), shape.table_depth);
    assert_eq!(gate.admit(&storage, &arena, &disk, depth), Ok(()));

    let departs = |member, held, shape| {
        Err(ShapeRefusal::Departs {
            member,
            held,
            shape,
        })
    };
    let more_ops = storage_of(AttachShape {
        read_ops: shape.read_ops + 1,
        ..shape
    });
    let fewer_commands = storage_of(AttachShape {
        read_commands: shape.read_commands - 1,
        ..shape
    });
    let ahead = storage_of(AttachShape {
        read_ahead: shape.read_ahead ^ 1,
        ..shape
    });
    let two_metadata = storage_of(AttachShape {
        metadata_commands: 2,
        ..shape
    });
    let joined = storage_of(AttachShape {
        write_join: 262_144,
        ..shape
    });
    for (storage, member, held, held_by_shape) in [
        (
            &more_ops,
            ShapeMember::ReadOps,
            shape.read_ops + 1,
            shape.read_ops,
        ),
        (
            &fewer_commands,
            ShapeMember::ReadCommands,
            shape.read_commands - 1,
            shape.read_commands,
        ),
        (
            &ahead,
            ShapeMember::ReadAhead,
            u32::from(shape.read_ahead ^ 1),
            u32::from(shape.read_ahead),
        ),
        (&two_metadata, ShapeMember::MetadataCommands, 2, 1),
        (&joined, ShapeMember::WriteJoin, 262_144, shape.write_join),
    ] {
        assert_eq!(
            gate.admit(storage, &arena, &disk, depth),
            departs(member, held, held_by_shape),
            "{member:?}"
        );
    }
    let half = buffer / 2;
    assert_eq!(
        gate.admit(&storage, &self::arena(half, buffer), &disk, depth),
        departs(ShapeMember::ReadBuffer, half, buffer)
    );
    assert_eq!(
        gate.admit(&storage, &self::arena(buffer, half), &disk, depth),
        departs(ShapeMember::ReceiveBuffer, half, buffer)
    );
    for depth in [depth - 1, depth + 1] {
        assert_eq!(
            gate.admit(&storage, &arena, &disk, depth),
            departs(
                ShapeMember::TableDepth,
                u32::from(depth),
                u32::from(shape.table_depth)
            )
        );
    }
    assert_eq!(
        gate.admit(&more_ops, &arena, &disk, depth - 1),
        departs(ShapeMember::ReadOps, shape.read_ops + 1, shape.read_ops)
    );
}

#[test]
fn the_serving_gate_refuses_each_input_that_departs_from_the_shape() {
    refuses_each_input_that_departs(EBS, 262_144);
}

#[test]
fn the_serving_gate_refuses_each_input_that_departs_from_the_shape_a_131_072_grant_selects() {
    refuses_each_input_that_departs(selected(131_072), 131_072);
}

#[test]
fn an_ebs_composition_over_a_131_072_grant_departs_at_its_first_member() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, 16, 131_072);
    let (storage, arena) = (storage_of(EBS), arena(262_144, 262_144));
    assert_eq!(
        HostGate::serving().admit(&storage, &arena, &disk, 16),
        Err(ShapeRefusal::Departs {
            member: ShapeMember::ReadCommands,
            held: 8,
            shape: 16,
        })
    );
}

#[test]
fn a_qualified_gate_admits_a_fixture_composition_that_the_serving_gate_refuses() {
    let registry = shared_table(Vec::new());
    let (disk, _control) = device(&registry, 8, 16_384);
    let (storage, arena) = (crate::storage::warm_sim::storage(1), arena(16_384, 16_384));
    assert_eq!(
        HostGate::qualified().admit(&storage, &arena, &disk, 8),
        Ok(())
    );
    assert_eq!(
        HostGate::serving().admit(&storage, &arena, &disk, 8),
        Err(ShapeRefusal::Departs {
            member: ShapeMember::ReadOps,
            held: 4,
            shape: 8,
        })
    );
}
