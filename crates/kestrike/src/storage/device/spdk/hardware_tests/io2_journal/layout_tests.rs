//! The journal tenure's plan: its layout beside the cell's, its bounds, and the blocks of a workload's records.

use super::super::cell::binding::filtered;
use super::super::cell::ops::Class;
use super::super::cell::owner::{Shape, cpus_of};
use super::super::cell::shape::Record as Stated;
use super::layout::{Planned, arena, blocks};
use super::tenure_tests::shape;
use super::volume_form::volume_on;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::delta::{Cause, Record, identity_of};
use crate::storage::recovery::delta_tests::{packed, packed_sectored, wide};
use crate::storage::{CpuSet, EXTENT_PAYLOAD, IO_UNIT, Storage};

/// At the cell's thirty-two delta units the plan's layout is the cell's. At each count from 1 to 40 and at 1,000 the slots, slot units and entries are the cell's, and the prefix is the floor of the cell's slots, the journal blocks and the rounding to a root block.
#[test]
fn the_layout_is_the_cells_with_journal_blocks_in_the_place_of_its_delta_units() {
    let shape = shape();
    let standing = shape.layout().unwrap();
    assert_eq!(Planned::new(&shape, 32).unwrap().layout, standing);
    let floor = standing.units - Planned::new(&shape, 32).unwrap().journal();
    for blocks in (1..=40).chain([1000]) {
        let plan = Planned::new(&shape, blocks).unwrap();
        let (layout, journal) = (plan.layout, plan.journal());
        let slots = (layout.slots, layout.slot_units, layout.entries);
        let cells = (standing.slots, standing.slot_units, standing.entries);
        assert_eq!(slots, cells);
        assert_eq!(layout.check_floor(), Ok(()));
        let units = layout.units;
        assert_eq!((units - journal, units % 4), (floor, 0), "{blocks} blocks");
        assert!(
            (blocks..blocks + 4).contains(&journal),
            "{journal} of {blocks}"
        );
        assert_eq!(plan.shape, shape);
    }
    let past = shape.bytes / IO_UNIT as u64;
    let refused = Planned::new(&shape, past).unwrap_err();
    assert_eq!(refused, "bytes: the metadata prefix fills the volume");
}

/// The plan counts its sequence arena as the cell counts its own. At the cell's thirty-two delta units, where the plan's layout is the cell's, the roots of the volume that the plan configures are the cell's count for shapes of a class of four extents: two whose slots bound the objects, one on each side of the step from one root to two, one whose payload bounds the objects below its slots, where the count by the slots alone is another, and one whose payload holds as many whole extents as one root's objects and a unit more, where a count of the extents rounded up takes a second root. A shape whose classes each fit one extent counts none.
#[test]
fn the_plan_counts_the_sequence_arena_as_the_cell_counts_it() {
    let four = |keys: u64, bytes: u64| {
        let mut shape = Shape {
            keys,
            bytes,
            ..shape()
        };
        (shape.classes[1].metadata, shape.classes[1].body) = (0, 4 * EXTENT_PAYLOAD as usize);
        shape
    };
    // The roots the plan configures and the cell's count, beside the pool's slots and the payload's extents.
    let counted = |shape: &Shape| {
        let plan = Planned::new(shape, 32).unwrap();
        assert_eq!(plan.layout, shape.layout().unwrap());
        let (config, _) = plan.configs().unwrap();
        let extents = shape.payload(&plan.layout).unwrap() as u64 / EXTENT_PAYLOAD;
        let roots = (config.volume().block_roots, shape.roots().unwrap());
        (roots, shape.keys + 1, extents)
    };
    for (keys, roots) in [(511, 1), (512, 2)] {
        let (counts, slots, extents) = counted(&four(keys, 256 << 20));
        assert!(slots < extents, "premise: the slots bound the objects");
        assert_eq!(counts, (roots, roots), "{keys} keys");
    }
    let tight = four(2047, 160 << 20);
    let (counts, slots, extents) = counted(&tight);
    assert!(extents < slots, "premise: the payload bounds the objects");
    let by_slots = arena(tight.largest().unwrap(), slots as usize, usize::MAX);
    assert_eq!((counts, by_slots), ((2, 2), Ok(4)));
    let mut edge = four(2047, 0);
    let prefix = edge.layout().unwrap().units;
    edge.bytes = (prefix + 1) * IO_UNIT as u64 + 512 * EXTENT_PAYLOAD;
    let (counts, slots, extents) = counted(&edge);
    assert!(
        extents == 512 && extents < slots,
        "premise: {extents} extents"
    );
    assert_eq!(counts, (1, 1), "512 objects fill one root");
    assert_eq!(counted(&shape()).0, (0, 0));
}

/// At the cell's thirty-two delta units the storage that the plan initializes is the cell's cold storage of the shape. The two read alike in their root descriptors, which state the caps, the engine's limit, the lease limit, the object rights and the reader limit, in their command limits, their recovery limits, their record form and their fill records, in their validated index geometry, and in their root and pool images, in which the slots and the sequence arena each size a field and the allocator's search bound stands as a figure of the pool image. The case reads both under the cell's own values, under a record that states other values, under a shape that states its CPU pair, whose recovery limits hold the pair's recovery CPUs in both, and under a shape of fourteen keys at a concurrency of eight. At that shape a changed load ratio, overflow ratio or object-rights term of the plan reads apart from the cell's, where the other shapes' twenty-five slots and concurrency of two round such a change away, and the case states its base buckets, overflow buckets and object rights.
#[test]
fn at_the_cells_delta_units_the_plans_storage_is_the_cells_cold_storage() {
    let stated = br#"{"read_ops":5,"read_commands":6,"read_ahead":2,"buffer_bytes":32768,"table_depth":12,"metadata_commands":2}"#;
    let recorded = Shape {
        record: Some(Stated::parse(stated).unwrap()),
        ..shape()
    };
    let pair = cpus_of(Ok(CpuSet::from_cpus(&[0, 1, 2]).unwrap()), Ok(5)).unwrap();
    let paired = Shape {
        cpus: Some(pair),
        ..shape()
    };
    let apart = Shape {
        keys: 14,
        concurrency: 8,
        ..shape()
    };
    let read = |storage: Storage<TestPlatform>| {
        let root = storage.root_descriptor().expect("a live storage");
        let index = storage.index_geometry().cloned();
        let commands = (storage.read_ops, storage.read_commands, storage.read_ahead);
        let metadata = (storage.metadata_commands, storage.metadata_retries);
        let images = format!("{:?} {:?}", storage.root_image, storage.pool.image);
        let limits = (storage.recovery, storage.record, storage.fill_records);
        (root, commands, metadata, limits, images, index)
    };
    for shape in [shape(), recorded, paired, apart] {
        let plan = Planned::new(&shape, 32).unwrap();
        assert_eq!(plan.layout, shape.layout().unwrap());
        let own = read(plan.storage().unwrap());
        let cells = read(shape.storage(false).unwrap());
        let (keys, concurrency) = (shape.keys, shape.concurrency);
        assert!(
            own == cells,
            "{keys} keys at concurrency {concurrency}:\n{own:?}\n{cells:?}"
        );
        if (keys, concurrency) == (14, 8) {
            let index = own.5.as_ref().expect("an index");
            let buckets = (index.shards()[0].base, index.shards()[0].overflow);
            assert_eq!(
                buckets,
                (4, 2),
                "premise: over 15 slots a load of 1/2 gives 4 base buckets, where 2/3 gives 2, and an overflow of 1/1 gives 2 overflow buckets, where 3/4 gives 1"
            );
            assert_eq!(
                own.0.object_rights, 9,
                "premise: a concurrency of 8 lies above the floor of 8 rights, which a concurrency of 2 reads"
            );
        }
        if shape.cpus.is_some() {
            assert_eq!(own.3.0.cpus, pair.recovery(), "the pair's recovery CPUs");
        }
    }
}

/// The volume that a plan takes for a shape that states its CPU pair is the storage's test volume, the fixture that a shape with no pair takes, in every value but the recovery CPUs it is handed: over the thread's own permitted CPUs the two are equal, at two sizes.
#[test]
fn the_volume_on_a_cpu_set_is_the_fixtures_volume_on_the_threads_cpus() {
    let permitted = CpuSet::current().expect("the thread's affinity mask");
    for (payload, units, slots) in [(64 << 20, 44, 25), (8 * IO_UNIT, 16, 1)] {
        let fixture = crate::storage::test_volume_with(payload, units, slots);
        assert_eq!(volume_on(permitted, payload, units, slots), fixture);
    }
}

/// The overlay installs `volume_form.start.rs` as `volume_form.rs` in the start-commit tree, so callers use the same `volume_on` signature in both trees.
#[test]
fn the_two_forms_of_the_plan_s_volume_hold_one_function_with_one_signature() {
    fn signatures(source: &str) -> Vec<String> {
        let (mut rest, mut found) = (source, Vec::new());
        while let Some(at) = rest.find("\npub(super) fn ") {
            let item = &rest[at + 1..];
            let end = item.find(" {\n").expect("a function's body");
            let words: Vec<&str> = item[..end].split_whitespace().collect();
            found.push(words.join(" "));
            rest = &item[end..];
        }
        found
    }
    let forms = [
        include_str!("volume_form.rs"),
        include_str!("volume_form.start.rs"),
    ];
    let [head, start] = forms.map(signatures);
    let signature = "pub(super) fn volume_on(cpus: CpuSet, payload: usize, units: u64, slots: usize) -> VolumeConfig";
    assert_eq!(head, [signature]);
    assert_eq!(head, start);
    for form in forms {
        assert!(!form.contains("#[cfg") && !form.contains("cfg!("));
        assert!(!form.contains("CpuSet::current"));
        let items = form.matches("\nfn ").count() + form.matches("\npub(crate) fn ").count();
        assert_eq!(items, 0, "each function is the module's own");
    }
    let [compiled, start] = forms;
    let fixture = "\n    crate::storage::test_volume_on(cpus, payload, units, slots)\n";
    assert!(compiled.contains(fixture) || compiled == start);
    assert!(start.contains("\n    VolumeConfig {\n"));
    assert!(!start.contains("write_join") && !start.contains("test_volume"));
}

/// Installs on the calling thread, for the rest of its life, a filter that answers each read of a thread's affinity with `EINVAL` and admits every other call, and returns the error number that a read behind it gives.
fn unread_affinity() -> Option<i32> {
    let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf: 0,
        k,
    };
    let read = u32::try_from(libc::SYS_sched_getaffinity).expect("a system call number");
    let invalid = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EINVAL).expect("an errno");
    // The system call's number is the first word of `seccomp_data`: the read jumps over the admitting statement.
    let filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, read),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, invalid),
    ];
    filtered(&filter);
    let unread = CpuSet::current().err();
    unread.and_then(|error| error.raw_os_error())
}

/// The premise of a case under a filter, read as the cell's cases read it: a thread of its own installs a filter that admits every call. `Err` names a host that refuses the install with `EPERM` or `ENOSYS`; any other panic of that thread is resumed.
fn filter_premise() -> Result<(), String> {
    let admit = libc::sock_filter {
        code: u16::try_from(libc::BPF_RET).expect("a BPF code fits 16 bits"),
        jt: 0,
        jf: 0,
        k: libc::SECCOMP_RET_ALLOW,
    };
    let Err(panic) = std::thread::spawn(move || filtered(&[admit])).join() else {
        return Ok(());
    };
    let said = panic.downcast_ref::<String>().map(String::as_str);
    let said = said.or_else(|| panic.downcast_ref::<&str>().copied());
    let refusal = |code: i32| std::io::Error::from_raw_os_error(code).to_string();
    let refused = |line: &str| {
        let installs = line.contains("premise: this thread installs");
        installs
            && [libc::EPERM, libc::ENOSYS]
                .map(refusal)
                .iter()
                .any(|text| line.ends_with(text))
    };
    match said {
        Some(said) if said.lines().any(refused) => {
            Err("this host refuses a seccomp filter".to_owned())
        }
        _ => std::panic::resume_unwind(panic),
    }
}

/// A shape that states its CPU pair plans where no read of the thread's affinity succeeds. A thread of the case's own installs a filter that answers every read of a thread's affinity with `EINVAL`. Behind it the plan of a shape that states a pair, which the case makes of fixed CPUs and reads from no host, is admitted, its configuration and the storage it builds hold the pair's recovery CPUs, and the filter still answers. A shape with no pair still takes the fixture's read: its plan ends in that read's panic. The filter answers a read and does not end the thread, so the case holds a plan that needs no read to succeed, and a read whose failure a plan dropped would pass it. The case is skipped on a host that refuses a seccomp filter.
#[test]
fn a_shape_that_states_its_cpu_pair_plans_with_no_read_of_the_threads_affinity() {
    if let Err(premise) = filter_premise() {
        eprintln!("skipped: {premise}");
        return;
    }
    let planned = || {
        let pair = cpus_of(Ok(CpuSet::from_cpus(&[0, 1, 2]).unwrap()), Ok(5)).unwrap();
        let einval = Some(libc::EINVAL);
        assert_eq!(unread_affinity(), einval, "premise: the filter's answer");
        let paired = Shape {
            cpus: Some(pair),
            ..shape()
        };
        let plan = Planned::new(&paired, 32).unwrap_or_else(|why| panic!("{why}"));
        let (config, _) = plan.configs().unwrap_or_else(|why| panic!("{why}"));
        let held = config.volume().recovery.cpus;
        assert_eq!(held, pair.recovery(), "the plan's configuration");
        let storage = plan.storage().unwrap_or_else(|why| panic!("{why}"));
        assert_eq!(storage.recovery.cpus, pair.recovery(), "the plan's storage");
        let unpaired = std::panic::catch_unwind(|| Planned::new(&shape(), 32).map(drop));
        let said = unpaired.expect_err("a shape with no pair reads the affinity");
        let said = said.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(said.starts_with("the thread's affinity mask"), "{said}");
        let unread = CpuSet::current().err();
        let unread = unread.and_then(|error| error.raw_os_error());
        assert_eq!(unread, einval, "premise: the filter stays behind the plans");
    };
    std::thread::scope(|scope| {
        if let Err(panic) = scope.spawn(planned).join() {
            std::panic::resume_unwind(panic);
        }
    });
}

/// The suffix's opening reserves the layout's journal blocks in one step and the uncertified bound is as many. The flush value is 1, above the age any block reaches on the tenure's clock, and the log holds 64 blocks unwritten at the most.
#[test]
fn the_bounds_reserve_the_whole_journal_in_one_step() {
    let plan = Planned::new(&shape(), 40).unwrap();
    let (journal, bounds) = (plan.journal(), plan.bounds);
    assert_eq!((bounds.step, bounds.limits.uncertified), (journal, journal));
    assert!(bounds.limits.bounded());
    let working = (bounds.limits.flush_ns, bounds.limits.queue_blocks);
    assert_eq!(working, (1, 64));
}

/// For a shape whose widest class fills four extents, the four extent words of its entry counted here from the class's bytes: at each sampled count, `blocks` is at or above the larger of the block counts the product's packer fills with that many REPLACE records of that entry under the two block encodings, and above that larger count by no more than one block and a tenth of the count, rounded down. For a class of 103 extents, four REPLACE records fill one block of the wider encoding and pass into a second of the narrower, and `blocks` counts the two: a count by the wider encoding's room alone would plan one. A count of none takes one block, and a count whose bytes pass `u64` is refused.
#[test]
fn the_blocks_of_a_count_hold_that_many_replace_records_as_the_product_packs_them() {
    let mut shape = shape();
    (shape.classes[1].metadata, shape.classes[1].body) = (0, 4 * EXTENT_PAYLOAD as usize);
    let entry = wide(0, 8, 4);
    let replace = Record::Replace {
        old: identity_of(&entry),
        cause: Cause::Evict,
        new: entry,
    };
    for count in [1, 23, 24, 25, 120, 215, 1000] {
        let records = vec![replace.clone(); count];
        let packed = packed(0, &records).len();
        let packed = packed.max(packed_sectored(0, &records).len());
        let planned = blocks(&shape, count as u64).unwrap() as usize;
        let most = packed + 1 + packed / 10;
        assert!((packed..=most).contains(&planned), "{planned} for {packed}");
    }
    assert_eq!(blocks(&shape, 0), Ok(1));
    assert!(blocks(&shape, u64::MAX).is_err());

    (shape.classes[1].metadata, shape.classes[1].body) = (0, 103 * EXTENT_PAYLOAD as usize);
    let entry = wide(0, 8, 103);
    let replace = Record::Replace {
        old: identity_of(&entry),
        cause: Cause::Evict,
        new: entry,
    };
    let four = vec![replace; 4];
    let encodings = (packed(0, &four).len(), packed_sectored(0, &four).len());
    assert_eq!(encodings, (1, 2), "the wider and the narrower encoding");
    assert_eq!(blocks(&shape, 4), Ok(2));
}

/// At the sizes of the workload of the binder's kind `ebs`, which the kind `io2` shares, and at the request rate of `ebs`, a tenure of the population and of both spans' misses is planned with journal blocks for the load's records and both spans': 600,000 objects on 64 GiB, and 18,000 misses a span, the mean count at 1,200 requests a second over 300 s with a miss share of 0.05. The kind `io2` takes its rate from a workload file of its own, which this case reads no line of. The plan is admitted, its prefix holds the cell's slots and the journal where the cell's layout holds 33 blocks, and its payload is the volume less that prefix.
#[test]
fn the_workloads_population_and_both_spans_fit_one_journal() {
    const POPULATION: u64 = 600_000;
    const MISSES: u64 = 1_200 * 300 / 20;
    let sized = |metadata, body| Class { metadata, body };
    let shape = Shape {
        bytes: 64 << 30,
        keys: POPULATION + 2 * MISSES,
        classes: vec![
            sized(48, 8192),
            sized(48, 15_743),
            sized(48, 241_011),
            sized(0, 8076),
        ],
        concurrency: 8,
        record: None,
        cpus: None,
    };
    let records = POPULATION + 2 * MISSES;
    let blocks = blocks(&shape, records).unwrap();
    let plan = Planned::new(&shape, blocks).unwrap();
    let cells = Planned::new(&shape, 32).unwrap();
    assert_eq!(
        (cells.layout, cells.journal()),
        (shape.layout().unwrap(), 33)
    );
    let (units, journal) = (plan.layout.units, plan.journal());
    assert!(journal >= blocks && blocks > 33, "{journal} blocks");
    assert_eq!(units - journal, cells.layout.units - 33);
    let payload = shape.payload(&plan.layout).unwrap() as u64;
    assert_eq!(payload, shape.bytes - units * IO_UNIT as u64);
    // The prefix is under a hundredth of the volume, and the payload holds the population and both spans' misses at the mean of the classes, which the workload weighs alike, with two units to spare for each.
    assert!(units * IO_UNIT as u64 * 100 < shape.bytes, "{units} units");
    let mean = shape.classes.iter().map(Class::staged).sum::<usize>() / shape.classes.len();
    assert!(payload / records > (mean + 2 * IO_UNIT) as u64);
}
