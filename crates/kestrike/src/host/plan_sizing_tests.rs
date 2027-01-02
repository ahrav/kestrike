use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::num::NonZeroU16;
use std::path::Path;

use super::super::tests::standing;
use super::super::{
    BUDGET, INTERVALS, Plan, ROLL_LEAST_US, Refused, SUFFIX, SUFFIX_REGION, coverage_ceiling,
};
use super::{Sizing, configured, rest};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::identity::Split;
use crate::failover::records::{Layout, SINGLE_REACH_LEN, UNIT_ENTRIES, VOLUME_MAX};
use crate::failover::report;
use crate::failover::zone_loop::config::{
    ATTACH_STARTS_PER_WINDOW, ATTACH_WINDOW_US, HOST_ROLES_MAX, REPLACEMENTS_INFLIGHT_MAX,
    STANDBY_TARGET_US, STANDBYS_PER_HOST_MAX,
};
use crate::failover::zone_loop::tests::config as zone_tests;
use crate::failover::zone_loop::tests::spread::Spread;
use crate::host::config::{
    CLIENTS_MAX, Client, Config, ConfigError, DEVICE_REPORT_PERIOD_FLOOR_US, ENGINE_BYTES,
    RESERVATION_COMMANDS,
};
use crate::host::lane::Plane;
use crate::net::ownership::Shard;
use crate::net::{FRAGMENT_LEN, GAP_WAIT_US, GET_WINDOW};
use crate::storage::checkpoint::Cut;
use crate::storage::page_coverage::{ENTRY_LEN, FENCE_SPAN_US, fence_fits, page_len};
use crate::storage::store::dynamo::text;
use crate::storage::store::{AT_ONCE, ITEM_LIMIT, Key};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    AttachShape, CapturePolicy, CpuSet, EXTENT_PAYLOAD, EngineBudget, FULL_FROM_US, FULL_MOST_US,
    FULL_PART, FULL_STEP_US, IO_UNIT, RATE_NEED_US, REPORT_SERVICE_US, ReservationLimits,
    StorageCharges, delta_room,
};

const GIB: u64 = 1 << 30;
const SIZING: [&str; 3] = ["volume_bytes", "keys_max", "object_bytes"];
const ENGINE: [&str; 4] = ["volume_bytes", "keys_max", "object_bytes", "engine_bytes"];

fn planned(config: &Config) -> Plan {
    standing(config).expect("the configuration plans")
}

fn standing_sizing(volume: u64, keys: u64, object: u64) -> Result<Sizing, Refused> {
    standing_within(volume, keys, object, ENGINE_BYTES)
}

fn standing_within(volume: u64, keys: u64, object: u64, engine: u64) -> Result<Sizing, Refused> {
    let config = configured(volume, keys, object, engine).expect("the sizing configures");
    Sizing::planned(&config, None, standing(&config)?, false)
}

fn mapped_plan(config: &Config, kind: DeviceKind) -> Plan {
    let mapped = crate::host::recover_reach_tests::mapped(kind);
    Plan::starting(config, CpuSet::empty(), Some(&mapped))
        .expect("the configuration plans on a mapped device")
}

fn on_aarch64(start: usize) -> usize {
    if start == BUDGET || !cfg!(target_arch = "x86_64") {
        return start;
    }
    let terms = start - start / (super::super::TERMS_MARGIN + 1) - size_of::<u64>();
    terms + terms / super::super::TERMS_MARGIN
}

fn sized(volume: u64, keys: u64, object: u64) -> Sizing {
    standing_sizing(volume, keys, object).expect("the sizing plans")
}

fn new_volume(volume: u64, keys: u64, object: u64) -> Result<Sizing, Refused> {
    Sizing::of(volume, keys, object, ENGINE_BYTES, None)
}

fn new_plan(config: &Config) -> Plan {
    Plan::starting(config, CpuSet::empty(), None).expect("the configuration plans a new volume")
}

const RATES: Option<(u64, u64)> = Some((64_000, 4_000_000_000));

fn client(host: u8) -> Client {
    Client {
        principal: u32::from(host),
        address: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, host), 4100),
    }
}

#[test]
fn a_sizing_s_figures_are_those_worked_by_hand_and_the_charge_of_its_initialized_storage() {
    let keys_bind = sized(GIB, 1024, 253_888);
    let layout = Layout {
        units: 4228,
        slots: 4,
        slot_units: 30,
        entries: 1156,
    };
    assert_eq!((keys_bind.layout, keys_bind.delta_blocks), (layout, 4099));
    assert_eq!((keys_bind.rest, keys_bind.placed_bytes), (1024, 253_952));
    assert_eq!(keys_bind.engine_budget, 1 << 28);
    let plan = planned(&configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap());
    let storage = plan.storage(TestPlatform::heap(4096));
    let storage = storage.expect("the storage initializes");
    assert_eq!(keys_bind.kept_places, 1156);
    let places = storage.init_peak() - keys_bind.engine_charge;
    assert!(places.abs_diff(1156 * 184) < 4_096, "{places}");

    let units_bind = sized(GIB, 8192, 253_888);
    assert_eq!(units_bind.rest, 3852 - 1_638 / 63);
}

/// A start over a volume that stands plans on its mapped device, on `ebs` as on the other kinds, whether the words name
/// the kind or leave it out. A command that plans such a volume with no mapped device prints more objects at rest than
/// the start leaves room for.
#[test]
fn a_plan_over_a_recorded_ebs_layout_rests_what_a_start_on_its_mapped_device_rests() {
    let new = sized(GIB, 8192, 253_888);
    let ebs = crate::host::recover_reach_tests::mapped(DeviceKind::Ebs);
    let config = configured(GIB, 8192, 253_888, ENGINE_BYTES).unwrap();
    let start = Plan::recorded(&config, CpuSet::empty(), Some(&ebs), &new.layout);
    let start = rest(&start.expect("the start plans by the record").storage);
    // By hand: 3,852 objects of 63 units rest where a plan keeps no unit for removals, as in the case above. A mapped
    // `ebs` device with no stated rate keeps one part in 16 of so small a payload.
    let kept = (GIB / 4_096 - new.layout.units) / 16;
    let rests = 3_852 - kept.div_ceil(63);
    assert_eq!(start, Some(rests));
    assert!(new.rest > rests, "premise: the units bind");
    for kind in [None, Some(&ebs)] {
        let over = Sizing::over(
            GIB,
            8192,
            253_888,
            ENGINE_BYTES,
            None,
            (kind, Some(&new.layout)),
        );
        assert_eq!(
            over.expect("the record plans").rest,
            rests,
            "{}",
            kind.is_some()
        );
    }
}

/// An operator who changes `engine_bytes` or a rate restarts over the layout that the volume's record holds, and a new
/// volume follows the new values. By hand: 1,700,000 keys have 64 slots and 7,016 for removals above them, and a budget
/// too small for the 7,016 lays a new volume out without them. 600,000 keys take four delta blocks a key up to 16,384
/// with no rate stated, and 262,144 at 256,000 operations and 4,000,000,000 bytes a second. A start that planned the
/// new values alone would meet another layout than the volume's in both. On `nvme` a plan that admits the recorded
/// layout can lack the tables of shared tail pages, and a volume with a row on such a page opens under none of those.
#[test]
fn a_changed_budget_or_rate_plans_a_volume_that_stands_in_its_own_layout_or_not_at_all() {
    let ebs = crate::host::recover_reach_tests::mapped(DeviceKind::Ebs);
    let over = |keys, engine, rates, recorded: Option<&Layout>| {
        let kind = (Some(&ebs), recorded);
        Sizing::over(64 * GIB, keys, 1_024, engine, rates, kind)
    };
    let new = |keys, engine, rates| over(keys, engine, rates, None).expect("a new volume plans");

    let stands = new(1_700_000, ENGINE_BYTES, None).layout;
    assert_eq!(stands.entries, 1_700_000 + 64 + 7_016);
    let refused = |engine| over(1_700_000, engine, None, Some(&stands)).is_err();
    let short = largest(refused, ENGINE_BYTES / 2, ENGINE_BYTES);
    let opens = over(1_700_000, short + 1, None, Some(&stands));
    assert_eq!(
        opens.expect("the least budget that holds it").layout,
        stands
    );
    let refusal = over(1_700_000, short, None, Some(&stands)).unwrap_err();
    assert_eq!(refusal.keys, ENGINE, "{refusal}");
    assert_eq!(new(1_700_000, short, None).layout.entries, 1_700_000 + 64);

    let fast = Some((256_000, 4_000_000_000));
    for (laid, stated, regions) in [
        (None, fast, (16_387, 262_147)),
        (fast, None, (262_147, 16_387)),
    ] {
        let stands = new(600_000, ENGINE_BYTES, laid);
        let opens = over(600_000, ENGINE_BYTES, stated, Some(&stands.layout));
        assert_eq!(
            opens.expect("the start plans by the record").layout,
            stands.layout
        );
        let replaced = new(600_000, ENGINE_BYTES, stated).delta_blocks;
        assert_eq!((stands.delta_blocks, replaced), regions);
    }
    let drive = crate::host::recover_reach_tests::mapped(DeviceKind::Nvme);
    let on_drive = |engine: Option<u64>, recorded| {
        let kind = (Some(&drive), recorded);
        Sizing::over(64 * GIB, 1_700_000, 1_024, engine, None, kind).expect("the drive's plan")
    };
    let laid = on_drive(None, None);
    let lowered = on_drive(Some(ENGINE_BYTES), Some(&laid.layout));
    assert_eq!((lowered.layout, laid.tails_lack), (laid.layout, None));
    assert!(lowered.tails_lack.is_some_and(|bytes| bytes > 0));
    let mut page = Page::read();
    page.states(
        "its owner's start plans by the layout in the volume's record, and is refused where the new value does not hold \
         that layout's charge. A new volume can take another layout under that value",
    );
    page.states(
        "Exit 0 says that the plan admits the recorded layout, and not yet that the volume opens warm.",
    );
    page.states(
        "A new volume's delta region follows the two rates ([The delta region of a \
         volume](#the-delta-region-of-a-volume)), so a replacement under a changed rate can take another layout.",
    );
}

#[test]
fn the_figures_follow_the_three_sizing_keys_under_another_configuration_of_an_owner() {
    let other = Config {
        endpoint: 7,
        port: 5000,
        clients: vec![client(11), client(12)],
        put: vec![11, 12],
        no_iommu: true,
        limits: ReservationLimits::new(16, RESERVATION_COMMANDS, 100_000, 200_000).unwrap(),
        ..configured(4 * GIB, 100_000, 20_000, ENGINE_BYTES).unwrap()
    };
    let recovery = CpuSet::from_cpus(&[1, 2]).unwrap();
    let plan = Plan::of(&other, recovery, None).expect("the configuration plans");
    let charge = StorageCharges::of(&plan.storage, Some(&plan.index)).unwrap();
    let sizing = sized(4 * GIB, 100_000, 20_000);
    assert_eq!(plan.layout(), sizing.layout);
    let places = charge.total().unwrap() - sizing.engine_charge;
    assert!(
        places.abs_diff(sizing.kept_places * 184) < 4_096,
        "{places}"
    );
    assert_eq!(rest(&plan.storage), Some(sizing.rest));
}

#[test]
fn a_sizing_under_both_rates_counts_each_kind_over_the_region_that_a_start_on_that_kind_lays_out() {
    let rates = (Some(256_000), Some(4_000_000_000));
    let kinds = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];
    for (keys, regions) in [
        (90_000, [16_387, 65_539, 65_539]),
        (300_000, [65_539, 65_539, 65_539]),
        (600_000, [262_147, 262_147, 65_539]),
    ] {
        let bare = configured(64 * GIB, keys, 1_024, 8 * ENGINE_BYTES).unwrap();
        let rated = Config {
            volume_iops: rates.0,
            volume_bytes_per_sec: rates.1,
            ..bare.clone()
        };
        let starts = kinds.map(|kind| {
            let config = match kind {
                DeviceKind::Ebs => &rated,
                DeviceKind::Nvme | DeviceKind::Hdd => &bare,
            };
            mapped_plan(config, kind).layout()
        });
        let laid = starts.map(|layout| crate::failover::records::delta_blocks(&layout));
        assert_eq!(laid, regions, "{keys} keys");
        let sizing = Sizing::of(
            64 * GIB,
            keys,
            1_024,
            8 * ENGINE_BYTES,
            rates.0.zip(rates.1),
        );
        let sizing = sizing.expect("the sizing plans");
        assert_eq!(sizing.layout, starts[0], "{keys} keys");
        let filled = |kind: usize, share: u64, unit_ns: u64| {
            let slot = u64::from(starts[kind].slot_units);
            regions[kind] / share * 1_000_000_000 / (slot * unit_ns)
        };
        assert_eq!(
            sizing.journal,
            [
                ("ebs", filled(0, 4, 32_768) + filled(0, 4, 16_384)),
                ("nvme", filled(1, 2, 20_480)),
                ("hdd", filled(2, 2, 122_071)),
            ],
            "{keys} keys, by hand: 8,192 bytes a unit at an eighth of the stated bytes and at half of that, at 400 MB \
             and at 64 MiB a second"
        );
    }
}

#[test]
fn a_sizing_of_a_kind_holds_the_figures_of_a_start_over_each_controller_of_that_kind() {
    let sized = |kind: Option<&NvmeBinding>| {
        let sizing = Sizing::on_kind(64 * GIB, 4_000_000, 1_024, GIB, None, kind);
        sizing.expect("the sizing plans")
    };
    let config = configured(64 * GIB, 4_000_000, 1_024, GIB).unwrap();
    let recovery = CpuSet::from_cpus(&[1, 2, 3, 4, 5, 6]).unwrap();
    let mut starts = 0;
    for row in crate::bind::IDENTITIES {
        let kind = NvmeBinding::of_kind(row.kind.name()).expect("the kind's word");
        if row.kind == DeviceKind::Ebs {
            assert_eq!(sized(Some(&kind)), sized(None));
        }
        let mapped = NvmeBinding {
            pci: row.identity.pci,
            ..crate::host::recover_reach_tests::mapped(row.kind)
        };
        let start = Plan::starting(&config, recovery, Some(&mapped));
        let start = start.expect("the start plans");
        let start = Sizing::planned(&config, Some(&mapped), start, false);
        assert_eq!(sized(Some(&kind)), start.unwrap(), "{row:?}");
        starts += 1;
    }
    assert_eq!(
        starts, 4,
        "one controller of `ebs`, one of `nvme` and two of `hdd`"
    );
    assert_eq!(NvmeBinding::of_kind("ssd"), None);
}

#[test]
fn a_refused_sizing_returns_the_plan_s_own_refusal() {
    let past_budget = standing_sizing(20 * GIB, 1_830_648, 20_000).unwrap_err();
    assert_eq!(past_budget.keys, ENGINE);
    let opens = "storage: EngineBudgetExceeded { limit: 268435456, used: 0, requested: 268438896 }; \
        the engine budget is `engine_bytes`";
    assert!(past_budget.refusal.starts_with(opens), "{past_budget}");
    for (volume, keys, object, named, words) in [
        (
            GIB,
            1024,
            u64::MAX,
            &["object_bytes"][..],
            "the largest object of 18446744073709551615 bytes passes its limit of 253888 bytes: an owner \
             caches objects of one extent, whose payload of 253952 bytes holds an object with the 64 bytes \
             of its metadata; set object_bytes to the limit, and over a volume that a larger value laid out \
             set keys_max to the count the start then names for the volume's record",
        ),
        (
            GIB,
            u64::MAX,
            4096,
            &["keys_max", "object_bytes"][..],
            "the entry cap passes its type",
        ),
        (
            GIB,
            0,
            4096,
            &SIZING[..],
            "storage config: MinFreeSlotsOutOfRange { min_free_slots: 64 }",
        ),
    ] {
        let refused = Sizing::of(volume, keys, object, ENGINE_BYTES, None).unwrap_err();
        assert_eq!((refused.keys, refused.refusal.as_str()), (named, words));
        let config = configured(volume, keys, object, ENGINE_BYTES).unwrap();
        assert_eq!(
            Plan::of(&config, CpuSet::empty(), None).unwrap_err(),
            refused
        );
    }
}

fn largest(admitted: impl Fn(u64) -> bool, from: u64, past: u64) -> u64 {
    assert!(admitted(from) && !admitted(past), "the search's two ends");
    let (mut low, mut high) = (from, past);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if admitted(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

fn most_keys(volume: u64, object: u64) -> u64 {
    largest(
        |keys| new_volume(volume, keys, object).is_ok(),
        1024,
        1 << 32,
    )
}

/// The most objects of `object` bytes that rest at the start of an owner over its mapped `ebs` volume, at the most keys
/// that the plan of a new volume admits with no rate stated.
fn ebs_start_rests(volume: u64, object: u64, rates: Option<(u64, u64)>) -> u64 {
    let (volume_iops, volume_bytes_per_sec) = rates.unzip();
    let config = Config {
        volume_iops,
        volume_bytes_per_sec,
        ..configured(volume, most_keys(volume, object), object, None).expect("the values")
    };
    rest(&mapped_plan(&config, DeviceKind::Ebs).storage).expect("the plan's watermarks")
}

fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn numbers(text: &str) -> impl Iterator<Item = u64> + '_ {
    text.split(|each: char| !each.is_ascii_digit() && each != ',')
        .map(|token| token.replace(',', ""))
        .filter_map(|digits| digits.parse().ok())
}

struct Page {
    raw: String,
    flat: String,
    held: BTreeSet<u64>,
}

fn document(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn flat(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Page {
    fn read() -> Self {
        let raw = document("../../docs/sizing.md");
        let flat = flat(&raw);
        Self {
            raw,
            flat,
            held: BTreeSet::new(),
        }
    }

    fn states(&mut self, sentence: &str) {
        assert!(self.flat.contains(sentence), "the page states: {sentence}");
        self.held.extend(numbers(sentence));
    }

    fn table(&mut self) -> (Vec<u64>, Vec<(u64, Vec<u64>)>) {
        let cells = |line: &str| -> Vec<String> {
            let row = line.trim().trim_matches('|');
            row.split('|').map(|cell| cell.trim().to_owned()).collect()
        };
        let first = (self.raw.lines()).skip_while(|line| !line.starts_with("| Volume "));
        let mut rows = first.take_while(|line| line.starts_with("| "));
        let header = cells(rows.next().expect("the table's header"));
        assert_eq!(header[..2], ["Volume", "Most `keys_max`"]);
        let objects: Vec<u64> = header[2..].iter().flat_map(|cell| numbers(cell)).collect();
        assert_eq!(objects.len(), header.len() - 2, "an object size a column");
        let volumes = rows.skip(1).map(|line| {
            let row = cells(line);
            let size: Vec<&str> = row[0].split(' ').collect();
            let volume = match size[..] {
                [count, "GiB"] => count.parse::<u64>().unwrap() << 30,
                [count, "TiB"] => count.parse::<u64>().unwrap() << 40,
                _ => panic!("a volume in GiB or TiB: {}", row[0]),
            };
            let counts: Vec<u64> = row[1..].iter().flat_map(|cell| numbers(cell)).collect();
            assert_eq!(counts.len(), objects.len() + 1, "{line}");
            (volume, counts)
        });
        let volumes: Vec<_> = volumes.collect();
        self.held.extend(objects.iter().copied());
        self.held.extend(
            volumes
                .iter()
                .flat_map(|(_, counts)| counts.iter().copied()),
        );
        (objects, volumes)
    }
}

#[test]
fn step_eight_of_the_activation_runbook_states_the_least_page_for_each_entry_a_key_takes() {
    let step = flat(&document("../../docs/runbooks/failover/RB-activation.md"));
    let least = 426_u64;
    let bytes = |entries: u64| grouped(page_len(entries as usize) as u64);
    assert_eq!(INTERVALS, 4, "the sentence names one to four entries a key");
    let sentence = format!(
        "give each page {least} entries or more for each entry that a key takes: a `C_page` of {} bytes or \
         more at one entry a key, {} entries ({} bytes) at two, {} ({}) at three and {} ({}) at four, where \
         the ceiling below admits at most {} pages.",
        bytes(least),
        grouped(2 * least),
        bytes(2 * least),
        grouped(3 * least),
        bytes(3 * least),
        grouped(4 * least),
        bytes(4 * least),
        grouped(coverage_ceiling() / (INTERVALS as u64 * least))
    );
    assert!(step.contains(&sentence), "step 8 states: {sentence}");
}

#[test]
fn step_nine_of_the_activation_runbook_states_the_sum_of_an_owner_whose_file_states_its_rates() {
    let step = flat(&document("../../docs/runbooks/failover/RB-activation.md"));
    let nvme = NvmeBinding::of_kind("nvme");
    let sum = |rates, kind| {
        let sizing = Sizing::on_kind(64 * GIB, 4_000_000, 1_024, GIB, rates, kind);
        grouped(sizing.expect("the sizing plans").budgets / 1_000_000)
    };
    let sentence = format!(
        "So 4,000,000 keys of 1,024 bytes on 64 GiB under an `engine_bytes` of {} sum to about {} MB at 64,000 \
         stated operations and 4,000,000,000 stated bytes a second, and to about {} MB with no rate stated.",
        grouped(GIB),
        sum(RATES, None),
        sum(None, None)
    );
    assert!(step.contains(&sentence), "step 9 states: {sentence}");
    let sentence = format!(
        "For an owner on `nvme` or `hdd` give `--kind` with that word: the command plans `ebs` without it, and the \
         same keys on `nvme` sum to about {} MB.",
        sum(None, nvme.as_ref())
    );
    assert!(step.contains(&sentence), "step 9 states: {sentence}");
}

/// An operator buys owners by these counts, so each rests its workload at the starts over the volumes that the page names,
/// and one owner fewer does not. By hand, where the slots bind: the keys and the 64 slots above them, less the kind's
/// share of them and the slots that removals hold for 172 ms. On `ebs` those are 1,024 and 10,058 slots, or 18,576 beside
/// the small puts of a stated rate, and on `nvme` 4,096 and 15,084. A count by the plan of a volume that maps no device,
/// which keeps 1,638 slots for removals, gives the feature store 219 owners.
#[test]
fn each_count_of_owners_that_the_sizing_page_gives_rests_its_workload_and_one_owner_fewer_does_not()
{
    let ebs = |keys: u64| keys + 64 - 1_024 - 10_058;
    let nvme = |keys: u64| keys + 64 - 4_096 - 15_084;
    let of = |gib: u64, keys: u64, object: u64, engine: Option<u64>| {
        configured(gib * GIB, keys, object, engine).expect("the values")
    };
    let example = of(64, 1_817_671, 20_000, None);
    let (volume_iops, volume_bytes_per_sec) = RATES.unzip();
    let rated = Config {
        volume_iops,
        volume_bytes_per_sec,
        ..example.clone()
    };
    let (session, feature) = (of(16, 1_831_881, 2_048, None), of(16, 1_831_881, 200, None));
    let drive = of(16, 1_831_821, 1_000, None);
    let larger = of(64, 10_004_096, 1_000, Some(1_557_237_088));
    let of_rates = 1_817_671 + 64 - 1_024 - 18_576;
    let (wanted, shared, local) = (200_000_000_u64, DeviceKind::Ebs, DeviceKind::Nvme);
    let rows = [
        (shared, session, 50_000_000, 28_u64, ebs(1_831_881)),
        (shared, feature, 400_000_000, 220, ebs(1_831_881)),
        (shared, example, wanted, 111, ebs(1_817_671)),
        (shared, rated, wanted, 112, of_rates),
        (local, drive, wanted, 111, nvme(1_831_821)),
        (local, larger, wanted, 21, nvme(10_004_096) + 7_016),
    ];
    for (kind, config, objects, owners, by_hand) in rows {
        let keys = config.keys_max;
        let start = mapped_plan(&config, kind);
        let rests = rest(&start.storage).expect("the plan's watermarks");
        assert_eq!(rests, by_hand, "{kind:?} {keys}");
        assert!(
            owners * rests >= objects && (owners - 1) * rests < objects,
            "{owners} owners of {keys} keys rest {rests} each of {objects}"
        );
        if kind == DeviceKind::Ebs {
            let figures = |plan: &Plan| {
                let arena = plan.dataplane().arena.validate();
                let arena = arena.expect("the arena validates").backing_len();
                (plan.layout(), plan.budgets(), arena, plan.shaped())
            };
            assert_eq!(
                figures(&start),
                figures(&new_plan(&config)),
                "the page gives these figures of both plans"
            );
        }
    }
    let mut page = Page::read();
    page.states(
        "Where this page names a plan that maps no device, that plan has the layout, the budgets, the arena and the \
         counts of requests of a start, and keeps less room for removals where the start's own room fits the volume.",
    );
}

/// Of two colors each holds one role of every shard, so 111 shards take 111 places in the smaller color. By hand: 11
/// hosts hold 110 places and 12 hold 120. 23 hosts give the smaller color 11, and so do 24 or 25 with one of its hosts
/// lost, so one shard keeps no standby; 24 whole, and 26 with one lost, give it 12.
#[test]
fn the_worked_example_s_shards_each_keep_a_standby_on_the_hosts_the_sizing_page_states() {
    let left = |hosts, colors, lost: &[u64]| {
        let partitions = 4;
        let zone = Spread {
            hosts,
            partitions,
            colors,
        };
        zone.unprotected(111, lost)
    };
    assert_eq!(
        (left(23, 2, &[]), left(24, 2, &[]), left(23, 3, &[])),
        (1, 0, 0)
    );
    assert_eq!(
        (left(24, 2, &[1]), left(25, 2, &[2]), left(26, 2, &[1])),
        (1, 1, 0)
    );
    assert_eq!(left(24, 3, &[1]), 0);
    let mut page = Page::read();
    page.states(
        "A shard's owner and its standby stand on hosts of two colors, so where the hosts have two colors each \
         color holds one role of every shard and takes 12 hosts for the 111 shards: 24 hosts in all, or 26 to \
         keep a standby for each shard with one host lost. Where they have three colors, 23 hosts and 24 are \
         enough.",
    );
}

/// A buyer reads these first, and may read no more. Each count of owners is his objects over the lesser of the two counts
/// that the command prints for one of them, and one owner fewer leaves some without a place.
fn head_of_the_page(page: &mut Page) {
    let mapped = crate::host::recover_reach_tests::mapped;
    let owner = |kind, keys, object, engine: Option<u64>| {
        let sizing = Sizing::on_kind(64 * GIB, keys, object, engine, None, Some(&mapped(kind)));
        sizing.expect("the owner plans")
    };
    let wanted = 200_000_000_u64;
    let ebs = owner(DeviceKind::Ebs, 1_817_671, 20_000, None);
    let owners = wanted.div_ceil(ebs.rest.min(ebs.carried));
    assert_eq!((ebs.rest < ebs.carried, owners), (true, 111));
    page.states(&format!(
        "**200,000,000 objects of 20,000 bytes on `ebs`** take {owners} owners. With their standbys those are {} \
         processes on {owners} volumes of 64 GiB, and they take {} hosts or more",
        2 * owners,
        (2 * owners).div_ceil(u64::from(HOST_ROLES_MAX))
    ));
    page.states(&format!(
        "Buy a type with {} network interfaces, {} processors and {} volume attachments",
        HOST_ROLES_MAX + 1,
        HOST_ROLES_MAX + 1,
        HOST_ROLES_MAX / 2 * 3
    ));
    // By hand: 5,749,423 keys and 7,080 slots above them, less 4,096 and the 15,084 that removals hold.
    let keys = 5_749_423;
    let drive = owner(DeviceKind::Nvme, keys, 1_000, Some(1 << 30));
    assert_eq!((drive.rest, drive.carried), (5_737_323, keys));
    let owners = wanted.div_ceil(drive.rest.min(drive.carried));
    page.states(&format!(
        "**200,000,000 objects of 1,000 bytes on `nvme`** take {owners} owners on {owners} drives, at any rate of PUTs \
         that they take. Each plans {} keys on 64 GiB, with an `engine_bytes` of {}.",
        grouped(keys),
        grouped(1 << 30)
    ));
    page.states(&format!(
        "Buy {owners} hosts of the type i9g.2xlarge, with one drive each, or {} of the type i9g.16xlarge, with eight.",
        owners.div_ceil(8)
    ));
    page.states("`--object-bytes` is your largest object, 253,888 bytes at the most.");
    assert!(
        configured(GIB, 1024, EXTENT_PAYLOAD - 63, None).is_ok_and(|config| Plan::of(
            &config,
            CpuSet::empty(),
            None
        )
        .is_err()),
        "one byte more is refused"
    );
    let filled = |short: bool| {
        let rows = (crate::storage::FILLS_A_BLOCK.iter()).filter(|row| row.1 == short);
        let (least, most): (Vec<_>, Vec<_>) = rows.map(|row| row.3).unzip();
        (*least.iter().min().unwrap(), *most.iter().max().unwrap())
    };
    let ((least, most), (least_short, most_short)) = (filled(false), filled(true));
    let short = DeviceKind::ALL.map(AttachShape::shortens_removals);
    assert_eq!(short, DeviceKind::ALL.map(|kind| kind == DeviceKind::Nvme));
    for sentence in [
        "A full block holds {} such PUTs, and {} on `nvme`.",
        "a full one holds {} PUTs that each evict an object, and {} on `nvme`.",
    ] {
        let sentence = sentence.replacen("{}", &format!("{least} to {most}"), 1);
        page.states(&sentence.replacen("{}", &format!("{least_short} to {most_short}"), 1));
    }
    page.states(
        "**The longest region needs a large volume:** 64 GiB on `nvme` and on `ebs`, and 4,370 GiB on `hdd`. On `ebs` it \
         also needs 178,956,971 stated bytes a second.",
    );
    let fast = |bytes| Some((256_000, bytes));
    for (kind, volume, rates, blocks) in [
        (DeviceKind::Nvme, 64 * GIB, None, 262_147),
        (DeviceKind::Nvme, 64 * GIB - 4_096, None, 65_539),
        (DeviceKind::Ebs, 64 * GIB, fast(178_956_971), 262_147),
        (DeviceKind::Ebs, 64 * GIB, fast(178_956_970), 65_539),
        (DeviceKind::Ebs, 64 * GIB - 4_096, fast(178_956_971), 65_539),
        (DeviceKind::Hdd, 4_370 * GIB, None, 262_147),
        (DeviceKind::Hdd, 4_369 * GIB, None, 65_539),
    ] {
        let plans = Sizing::on_kind(
            volume,
            4_000_000,
            1_000,
            1 << 32,
            rates,
            Some(&mapped(kind)),
        );
        let plans = plans.expect("the owner plans");
        assert_eq!(plans.delta_blocks, blocks, "{kind:?} {volume} {rates:?}");
    }
    let ten_seconds = |kind| {
        let paced = super::super::unit_ns(AttachShape::pass_share(kind).0);
        grouped(super::super::ROLL_US * 1_000 / paced * 41)
    };
    assert_eq!(ten_seconds(DeviceKind::Ebs), ten_seconds(DeviceKind::Hdd));
    page.states(&format!(
        "A whole pass does not fit them above {} objects on `ebs` and on `hdd`, nor above {} on `nvme`.",
        ten_seconds(DeviceKind::Ebs),
        ten_seconds(DeviceKind::Nvme)
    ));
    let pressed = |kind| AttachShape::pressed_share(kind, None, 0);
    let (drive, ebs, disk) = (
        pressed(DeviceKind::Nvme),
        pressed(DeviceKind::Ebs),
        pressed(DeviceKind::Hdd),
    );
    let paced = |kind| AttachShape::pass_share(kind).0;
    let each = |bytes| grouped(super::super::unit_ns(bytes));
    let spread = AttachShape::pass_spread(DeviceKind::Hdd).expect("a slow pass on a rotating disk");
    page.states(&format!(
        "| `nvme` | each {} nanoseconds, {} MB a second | each {} nanoseconds | nothing |",
        each(drive),
        drive / 1_000_000,
        each(paced(DeviceKind::Nvme))
    ));
    page.states(&format!(
        "| `ebs` | at {} MiB a second once the journal has less than half of its region left, and at {} once it has less \
         than a quarter left or at most the blocks that a paced pass lets in.",
        (ebs / 2) >> 20,
        ebs >> 20
    ));
    page.states(&format!(
        "| each {} nanoseconds, {} MiB a second | a volume that states more bytes a second | | `hdd` | each {} \
         nanoseconds, {} MiB a second, on a volume of up to 9,309 GiB, and faster with the length from there on, at {} \
         MiB a second from 12,800 GiB on | each {} nanoseconds, {} MiB a second | a longer volume, from 9,310 GiB on |",
        each(paced(DeviceKind::Ebs)),
        paced(DeviceKind::Ebs) >> 20,
        each(disk),
        disk >> 20,
        AttachShape::pressed_share(DeviceKind::Hdd, None, 12_800 * GIB) >> 20,
        each(spread),
        spread >> 20
    ));
    page.states(&format!(
        "The longest region of a new volume is {} blocks, and half of it {}.",
        grouped(262_147),
        grouped(262_147 / 2)
    ));
}

#[test]
fn the_sizing_page_states_the_plan_s_figures() {
    // The page states the figures of an aarch64 build.
    if !cfg!(target_arch = "aarch64") {
        return;
    }
    let mut page = Page::read();
    let destroys = "**`measure-host run` destroys all data on each drive that it is given.** It writes over the drives \
                    ahead of its measuring, so name only drives that hold nothing you keep.";
    let evicts_nothing = "Do not use `measure-host run` for this: it writes over the whole drive and evicts nothing.";
    page.states(destroys);
    page.states(evicts_nothing);
    for paragraph in page.raw.split("\n\n").map(flat) {
        assert!(
            !paragraph.contains("measure-host run")
                || paragraph.starts_with(destroys)
                || paragraph.contains(evicts_nothing),
            "a paragraph that names the command warns of the loss itself: {paragraph}"
        );
    }

    head_of_the_page(&mut page);
    let (objects, volumes) = page.table();
    assert_eq!(objects, [4096, 20_000, 65_536, EXTENT_PAYLOAD - 64]);
    let entry = crate::host::recover_reach_tests::mapped(DeviceKind::Nvme);
    let places = |engine_bytes: Option<u64>| {
        let config = configured(64 * GIB, 978_469, 4_096, engine_bytes).expect("the values");
        let plan = Plan::of(&config, CpuSet::empty(), Some(&entry)).expect("a drive's plan");
        let (kept, slots) = plan.kept_tails().expect("the plan keeps tails");
        ([kept as u64, slots as u64], plan.every_place())
    };
    let ([kept, slots], _) = places(None);
    let ([stated, _], every) = places(Some(ENGINE_BYTES));
    page.states(&format!(
        "At 978,469 keys of 4,096 bytes on 64 GiB an owner on `nvme` with the absent key keeps a place for {} of {} \
         slots. A stated {} gives {} slots one, and a stated {} gives each slot one.",
        grouped(kept),
        grouped(slots),
        grouped(ENGINE_BYTES),
        grouped(stated),
        grouped(every)
    ));
    let delta = sized(GIB, 4096, 4096).delta_blocks;
    assert_eq!(sized(GIB, 1 << 20, 4096).delta_blocks, delta);
    for (volume, counts) in &volumes {
        let (keys, rests) = (counts[0], &counts[1..]);
        for (object, stated) in objects.iter().zip(rests) {
            assert_eq!(most_keys(*volume, *object), keys, "{volume} {object}");
            let sizing = new_volume(*volume, keys, *object).expect("the table's sizing plans");
            assert_eq!(sizing.rest, *stated, "{volume} {object}");
            assert!(sizing.rest <= keys);
            let above = new_volume(*volume, keys + 1, *object).unwrap_err();
            assert!(above.refusal.contains("EngineBudgetExceeded"), "{above}");
        }
    }
    let laid = |blocks: u64| {
        let rows = volumes.iter().filter(move |(volume, counts)| {
            new_volume(*volume, counts[0], 4096).unwrap().delta_blocks == blocks
        });
        rows.map(|(volume, _)| volume / GIB).collect::<Vec<_>>()
    };
    assert_eq!(
        (laid(delta), laid(65_539)),
        (vec![4, 1024], vec![16, 20, 64, 256])
    );
    page.states(&format!(
        "Each row is of a new volume, whose delta region follows its keys: at these counts a volume of 16 GiB \
         to 256 GiB lays out 65,539 delta blocks, and one of 4 GiB or of 1 TiB {}.",
        grouped(delta)
    ));
    page.states(&format!(
        "Every other table and figure of this page for an EBS volume is of a volume of {} blocks, but for those \
         of a new volume at the most keys of its size: the table of the objects that rest, the table of a \
         start's allowance, and the figures of an owner of {} keys on 64 GiB.",
        grouped(delta),
        grouped(most_keys(64 * GIB, 20_000))
    ));
    let keys: Vec<u64> = volumes.iter().map(|(_, counts)| counts[0]).collect();
    assert!(keys[0] < 2_000_000 && keys.is_sorted_by(|small, large| small > large));
    page.states(
        "Under the absent `engine_bytes` the plan admits a `keys_max` under two million, and a lower one on a \
         larger volume.",
    );
    let column = objects.iter().position(|object| *object == 20_000).unwrap() + 1;
    let (share, most) = (
        super::super::SLOT_SHARE as u64,
        super::super::FREE_SLOTS_MOST as u64,
    );
    let spared = u64::from(super::super::SPARE);
    // What 4,000,000,000 bytes a second retire in 172 ms, in objects of 68,400 bytes.
    let rated = 10_058_u64;
    let floor = |keys: u64| spared.max(((keys + spared) / share).min(most) + rated);
    let slots_leave = |keys: u64| keys + spared - floor(keys);
    let binding = |units: bool| {
        let rows = volumes
            .iter()
            .filter(move |(_, counts)| (counts[column] < slots_leave(counts[0])) == units);
        rows.map(|(volume, _)| volume / GIB).collect::<Vec<_>>()
    };
    assert_eq!(
        (binding(true), binding(false)),
        (vec![4, 16, 20], vec![64, 256, 1024])
    );
    let fewer = most + rated - spared;
    assert!((volumes.iter()).all(|(_, counts)| slots_leave(counts[0]) == counts[0] - fewer));
    page.states(&format!(
        "In the column of 20,000 bytes the units bind on 4 GiB, on 16 GiB and on 20 GiB. From 64 GiB \
         on the count is `keys_max` less {}",
        grouped(fewer)
    ));
    page.states(&format!(
        "The share is one slot in {}, up to {}, on an EBS volume.",
        grouped(share),
        grouped(most)
    ));
    page.states(&format!(
        "The most keys of the table below leave no slots above them, and an owner on `ebs` with no stated rate holds {} \
         slots for removals beside the share. So an owner of {} entries or more rests `keys_max` less {} objects there.",
        grouped(rated),
        grouped(share * most),
        grouped(fewer)
    ));
    let columns = [
        (DeviceKind::Ebs, None),
        (DeviceKind::Ebs, Some(4_000_000_000)),
        (DeviceKind::Nvme, None),
        (DeviceKind::Hdd, None),
    ];
    for keys in [410_000, 1_048_576, 4_000_000] {
        let rests = columns.map(|(kind, bytes)| {
            let config = Config {
                volume_iops: bytes.map(|_| 64_000),
                volume_bytes_per_sec: bytes,
                ..configured(64 * GIB, keys, 1_000, 4 * GIB).expect("the sizing configures")
            };
            let rests = rest(&mapped_plan(&config, kind).storage);
            rests.expect("the plan's watermarks")
        });
        // 7,016 slots stand above the keys and the 64. Removals hold 15,084 on `nvme` and those 7,016 on `hdd`.
        let part = (keys + spared).min(1 << 20) / 256;
        assert_eq!(
            rests[2..],
            [
                keys + spared - part - (15_084 - 7_016),
                keys + spared - part
            ]
        );
        page.states(&format!(
            "| {} | {} | {} | {} | {} |",
            grouped(keys),
            grouped(rests[0]),
            grouped(rests[1]),
            grouped(rests[2]),
            grouped(rests[3])
        ));
    }
    let allowance = |volume: u64| {
        let plan = planned(&configured(volume, 1024, EXTENT_PAYLOAD - 64, ENGINE_BYTES).unwrap());
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        let largest = plan.storage.largest_geometry().total_units();
        let rest = (plan.storage.geometry().payload_units() / 32).min(1_638);
        (marks.retired_units - 1 - rest, largest)
    };
    let ((small, charge), (full, _)) = (allowance(32 << 20), allowance(1024 * GIB));
    assert_eq!((small % charge, full % charge), (0, 0));
    page.states(&format!(
        "The allowance is the units of {} objects of the largest size and one unit, or one payload unit in \
         {} where that is more, up to the units of {} such objects and one unit: two journal blocks hold the \
         REMOVE records of {} objects. Where the largest object is {} bytes the allowance reaches that \
         value from {} payload units on.",
        small / charge,
        super::super::ALLOWANCE_SHARE,
        full / charge,
        2 * super::super::removals_written_a_block(false),
        grouped(EXTENT_PAYLOAD - 64),
        grouped(super::super::ALLOWANCE_SHARE * (full + 1))
    ));
    page.states(
        "Above the allowance the plan holds units for what the volume removes in 172 ms. On `ebs` with no rate stated those \
         are 167,968 units, and at most one part in 16 of the payload.",
    );
    let wide = configured(1024 * GIB, 1024, EXTENT_PAYLOAD - 64, ENGINE_BYTES).unwrap();
    let wide = mapped_plan(&wide, DeviceKind::Ebs);
    let marks = wide.storage.volume().maintenance.expect("watermarks");
    let low = marks.low_units;
    for (volume, counts) in volumes.iter().filter(|(volume, _)| *volume >= 16 * GIB) {
        let row = configured(*volume, counts[0], EXTENT_PAYLOAD - 64, ENGINE_BYTES).unwrap();
        let row = mapped_plan(&row, DeviceKind::Ebs);
        let small = row.shaped().small_puts;
        assert_eq!((row.shaped().puts, small), (4, 26), "{volume}");
        let marks = row.storage.volume().maintenance.expect("watermarks");
        // By hand: each small put holds up to 4 units that the mark counts once.
        assert_eq!(marks.low_units, low + 4 * u64::from(small), "{volume}");
        page.states(&format!(
            "Both stand whole in the column of 253,888 bytes from 16 GiB on, where the mark is {} units, of which {} \
             are the allowance and 167,968 the units of the rate",
            grouped(marks.low_units),
            grouped(marks.retired_units - 167_968)
        ));
    }
    assert_eq!(wide.shaped().small_puts, 0);
    page.states(&format!(
        "A plan of 1,024 keys on 1 TiB holds no small put, and its mark is {}.",
        grouped(low)
    ));
    let short = 2 * super::super::removals_written_a_block(true);
    let units = short * charge + 1;
    page.states(&format!(
        "On `nvme` the allowance counts two journal blocks of up to {} removed objects each, so there it goes up to {} \
         units, {} MB, from {} payload units on.",
        short / 2,
        grouped(units),
        units * IO_UNIT as u64 / 1_000_000,
        grouped(super::super::ALLOWANCE_SHARE * units)
    ));

    let example = new_volume(64 * GIB, most_keys(64 * GIB, 20_000), 20_000).unwrap();
    page.states(&format!(
        "kestrike-inspect plan --volume-bytes {} --keys-max {} --object-bytes 20000",
        64 * GIB,
        most_keys(64 * GIB, 20_000)
    ));
    let region = |rates| {
        let sizing = Sizing::of(64 * GIB, 600_000, 1_024, ENGINE_BYTES, rates);
        sizing.expect("the sizing plans").delta_blocks
    };
    let stated = Some((256_000, 4_000_000_000));
    assert_eq!((region(None), region(stated)), (16_387, 262_147));
    page.states(
        "On 64 GiB, 600,000 keys of 1,024 bytes take 16,387 delta blocks with no rate stated and 262,147 at 256,000 \
         operations and 4,000,000,000 bytes a second.",
    );
    let unit = IO_UNIT as u64;
    let taken = objects.iter().map(|object| {
        let plan = planned(&configured(GIB, 1024, *object, ENGINE_BYTES).unwrap());
        plan.storage.largest_geometry().units(0)
    });
    let taken: Vec<u64> = taken.collect();
    page.states(&format!(
        "An object of that size takes {}, {}, {} and {} units of {} bytes in the four columns.",
        taken[0],
        taken[1],
        taken[2],
        taken[3],
        grouped(unit)
    ));
    page.states(&format!(
        "which is {} bytes where the configuration omits the key",
        grouped(example.engine_budget as u64)
    ));
    assert_eq!(example.engine_budget as u64, ENGINE_BYTES);
    page.states(&format!(
        "{} bytes an entry for the warm attach",
        super::super::WARM_AN_ENTRY
    ));
    let listed = planned(&configured(128 * GIB, 20_000_000, 1024, 4 * GIB).unwrap());
    let (an_entry, a_region, region) = (8_u64, 4_u64, 256_u64);
    let regions = listed.storage.geometry().payload_units().div_ceil(region);
    let lists = an_entry * u64::from(listed.layout().entries) + a_region * regions;
    let place = listed.place_bytes() as u64;
    assert!(
        (lists..=lists + 64).contains(&place),
        "{place} bytes of lists for {lists} bytes of links and heads"
    );
    page.states(&format!(
        "The lists take {an_entry} bytes an entry and {a_region} bytes for each {region} payload units"
    ));
    page.states(&format!(
        "{} bytes an entry for its copy of the cut, {} bytes for each unit of the checkpoint slot",
        super::super::CUT_AN_ENTRY,
        grouped(crate::storage::checkpoint::PER_UNIT as u64)
    ));
    let pass = |entries: usize| (entries.div_ceil(744) * (65_536 + 24), 88 * entries);
    let mut given = Cut::provided(4_160, &EngineBudget::unlimited());
    let room = given.side_list().capacity() * size_of::<u64>();
    assert_eq!((given.bytes(), room), pass(4_160));
    let taken = [
        (64 * GIB, 1_024, ENGINE_BYTES),
        (64 * GIB, 1_000_000, ENGINE_BYTES),
        (64 * GIB, most_keys(64 * GIB, 1_024), ENGINE_BYTES),
        (128 * GIB, 20_000_000, 4 * GIB),
    ];
    let taken = taken.map(|(volume, keys, engine)| {
        let plan = new_plan(&configured(volume, keys, 1024, engine).unwrap());
        let layout = plan.layout();
        let (copy, side) = pass(layout.entries as usize);
        let stage = layout.slot_units as usize * crate::storage::checkpoint::PER_UNIT;
        assert!(copy + stage <= plan.headroom(), "{keys} keys");
        let mut charged = EngineBudget::unlimited();
        CapturePolicy::new(plan.capture, 0, &mut charged).expect("the plan's side list");
        assert!(side <= charged.used(), "{keys} keys");
        (copy, copy + side)
    });
    let printed = taken.map(|(_, both)| grouped(both as u64));
    page.states("chunks of 65,536 bytes, which hold 744 entries each and take 24 bytes of a list");
    page.states(&format!(
        "{} bytes at 1,024 keys, {} at 1,000,000 and {} at {}, of which the copy takes {}.",
        printed[0],
        printed[1],
        printed[2],
        grouped(most_keys(64 * GIB, 1_024)),
        grouped(taken[2].0 as u64)
    ));
    let (many, raised) = (20_000_000_u64, 4 * GIB);
    let refused = standing_within(128 * GIB, many, 1024, ENGINE_BYTES).unwrap_err();
    assert_eq!(refused.keys, ENGINE);
    let large = |rates| {
        let sizing = Sizing::of(128 * GIB, many, 1024, raised, rates);
        sizing.expect("the larger owner plans")
    };
    let (large, bare) = (large(RATES), large(None));
    page.states(&format!(
        "At {} keys of {} bytes on 128 GiB, under an `engine_bytes` of {} and with 64,000 operations and \
         4,000,000,000 bytes a second stated, the engine charge is {} bytes, the start's allowance about {} MB, the \
         capture's headroom {} bytes and the sum about {} MB. With no rate stated the allowance is about {} MB and \
         the sum about {} MB.",
        grouped(many),
        grouped(1024),
        grouped(raised),
        grouped(large.engine_charge as u64),
        grouped(large.allowance as u64 / 1_000_000),
        grouped(large.headroom as u64),
        grouped(large.budgets / 1_000_000),
        grouped(bare.allowance as u64 / 1_000_000),
        grouped(bare.budgets / 1_000_000)
    ));
    assert_eq!(
        large.budgets,
        raised + (large.allowance + large.headroom) as u64
    );
    let mixed = |engine| planned(&configured(64 * GIB, 978_469, 241_011, engine).unwrap());
    let absent = mixed(ENGINE_BYTES);
    let (kept, slots) = absent.kept_tails().expect("the plan keeps tails");
    let place = AttachShape::facts(DeviceKind::Ebs).kept_bytes.place_bytes();
    let past_a_unit = |body: u64| 108 + 4 * ((body + 48).div_ceil(8_192) + 1) + 48;
    let most = AttachShape::facts(DeviceKind::Ebs).kept_bytes.most() as u64;
    let bodies = (1..64).map(|units| units * 4_096);
    let longest = bodies.take_while(|&body| past_a_unit(body) <= most).last();
    page.states(&format!(
        "On `ebs`, with 48 bytes of metadata, these are the bodies of 4,096 to {} bytes.",
        grouped(longest.expect("a body of one unit"))
    ));
    let every = largest(
        |engine| mixed(engine).kept_tails().unwrap().0 < slots,
        ENGINE_BYTES,
        2 * ENGINE_BYTES,
    ) + 1;
    assert_eq!(
        absent.every_place(),
        every,
        "the figure that a start prints"
    );
    page.states(&format!(
        "At 978,469 keys of 241,011 bytes on 64 GiB the absent `engine_bytes` gives {} of {} slots a place of \
         {place} bytes, and an `engine_bytes` of {} gives each slot one.",
        grouped(kept as u64),
        grouped(slots as u64),
        grouped(every)
    ));
    page.states("owners of 8,000,000 and of 20,000,000 keys started cold");
    let unit_entries = crate::failover::records::UNIT_ENTRIES;
    let shared = super::super::unit_ns(crate::storage::AttachShape::SHARED_PASS.0);
    assert_eq!(super::super::UNIT_SHARE, 8_192);
    page.states("A unit's write and its read-back take 8,192 bytes of the recovery share");
    page.states(&format!(
        "A pass on an EBS volume and on a rotating disk writes one unit of {unit_entries} entries each {} \
         nanoseconds, under a share of {} MiB a second.",
        grouped(shared),
        crate::storage::AttachShape::SHARED_PASS.0 >> 20
    ));
    let spread = crate::storage::AttachShape::pass_spread(DeviceKind::Hdd).unwrap();
    let spread_ns = super::super::unit_ns(spread);
    page.states(&format!(
        "Any other pass there takes {} MiB a second, one unit each {} nanoseconds: {} s for {} entries, and above \
         {} entries longer than the capture ceiling.",
        spread >> 20,
        grouped(spread_ns),
        410_000_u64.div_ceil(unit_entries) * spread_ns / 1_000_000_000,
        grouped(410_000),
        grouped(super::super::CAPTURE_CEILING_NS / spread_ns * unit_entries),
    ));
    page.states(&format!(
        "Above {} entries its paced writes alone pass the roll cap of {} seconds.",
        grouped(super::super::ROLL_PASS_ENTRIES),
        super::super::ROLL_US / 1_000_000
    ));
    page.states(&format!(
        "A requested exit takes the time of the passes it meets, and its cap of {} seconds counts from the \
         request's receipt",
        super::super::ROLL_US / 1_000_000
    ));
    let ceiling_ns = super::super::CAPTURE_CEILING_NS;
    page.states(&format!(
        "Above {} entries the paced writes alone pass the capture ceiling of {} seconds",
        grouped(ceiling_ns / shared * unit_entries),
        ceiling_ns / 1_000_000_000
    ));
    let (report_s, reports) = (10, 6);
    assert_eq!(report_s * reports, ceiling_ns / 1_000_000_000);
    page.states(&format!(
        "Where its host reports each {report_s} s, a pass of {} seconds or more stands in six reports in a row, on \
         which the ticket `publication-stuck` names a sound owner",
        report_s * reports
    ));
    page.states(&format!(
        "over more than {} entries the paced writes alone take that long.",
        grouped(ceiling_ns / shared * unit_entries)
    ));
    let slot_ns = AttachShape::pass_slot_ns;
    assert_eq!(slot_ns(DeviceKind::Ebs), slot_ns(DeviceKind::Hdd));
    page.states(&format!(
        "The plan reckons a pass with its walk over the keys as well, {} nanoseconds a key on an EBS volume and on a \
         rotating disk and {} on an NVMe device",
        grouped(slot_ns(DeviceKind::Ebs)),
        grouped(slot_ns(DeviceKind::Nvme))
    ));
    // The least count of keys whose pass takes more than the ceiling, by halving.
    let reaches = |kind, share: u64| {
        let lasts = |keys| super::super::pass_ns(keys, super::super::unit_ns(share), slot_ns(kind));
        let (mut within, mut past) = (1, 1 << 32);
        while past - within > 1 {
            let keys = within + (past - within) / 2;
            match lasts(keys) > ceiling_ns {
                true => past = keys,
                false => within = keys,
            }
        }
        grouped(past)
    };
    let paced = |kind| reaches(kind, AttachShape::pass_share(kind).0);
    let pressed = |kind, bytes| reaches(kind, AttachShape::pressed_share(kind, bytes, 0));
    // A pressed pass on `ebs` takes an eighth of the stated bytes where that is more than its own share.
    let share = AttachShape::pressed_share(DeviceKind::Ebs, None, 0);
    let (slow, fast) = (8 * share, 4_194_304_000);
    let stated = |bytes| AttachShape::pressed_share(DeviceKind::Ebs, Some(bytes), 0);
    assert_eq!((stated(slow), stated(slow + 8)), (share, share + 1));
    page.states(&format!(
        "| `ebs`, {} stated bytes a second or fewer, or none | {} | {} | | `ebs`, {} stated bytes a second | {} | {} | \
         | `nvme` | {} | {} | | `hdd` | {} | {} | | `hdd`, a pass that nothing waits for | {} | |",
        grouped(slow),
        paced(DeviceKind::Ebs),
        pressed(DeviceKind::Ebs, None),
        grouped(fast),
        paced(DeviceKind::Ebs),
        pressed(DeviceKind::Ebs, Some(fast)),
        paced(DeviceKind::Nvme),
        pressed(DeviceKind::Nvme, None),
        paced(DeviceKind::Hdd),
        pressed(DeviceKind::Hdd, None),
        reaches(DeviceKind::Hdd, spread)
    ));
    let wide = standing_within(64 * GIB, 8_000_000, 1024, 2 * GIB).expect("8,000,000 keys plan");
    let written = u64::from(wide.layout.entries).div_ceil(unit_entries);
    let pass_ms = written * shared / 1_000_000;
    let regions = {
        let laid =
            Sizing::of(64 * GIB, 8_000_000, 1024, 2 * GIB, None).expect("a new volume plans");
        let kind = crate::host::recover_reach_tests::mapped(DeviceKind::Hdd);
        let disk = Sizing::on_kind(4_370 * GIB, 8_000_000, 1024, 16 * GIB, None, Some(&kind));
        let disk = disk.expect("a new disk plans");
        [wide.delta_blocks, laid.delta_blocks, disk.delta_blocks]
    };
    assert_eq!((regions, pass_ms), ([16_387, 65_539, 262_147], 23_839));
    let room = regions[1];
    page.states(&format!(
        "A tenure of 8,000,000 keys holds at most the {} blocks of its delta region above its last settled cut",
        grouped(room)
    ));
    let rate = (room / 2 * 1_000).div_ceil(pass_ms);
    page.states(&format!(
        "it spans half the room, {} blocks, from that count over the pass's time: {rate} blocks a second at \
         8,000,000 keys, whose pass takes 23.8 s, which is {rate} fills a second where each fill takes a block \
         of its own",
        grouped(room / 2),
        rate = grouped(rate)
    ));
    let of_region = |room: u64| grouped((room / 2 * 1_000).div_ceil(pass_ms));
    page.states(&format!(
        "Over the {} blocks of a volume that an earlier build laid out it is {}, and over the {} of a new rotating \
         disk of 4,370 GiB or more {}.",
        grouped(regions[0]),
        of_region(regions[0]),
        grouped(regions[2]),
        of_region(regions[2])
    ));
    let room = wide.delta_blocks;
    let large = configured(64 * GIB, 8_000_000, 1024, 2 * GIB).expect("8,000,000 keys configure");
    let (half, margin) = (room / 2, planned(&large).suffix.margin);
    page.states(&format!(
        "twice the half, {} blocks, less the blocks that one pass lets in at the tenure's pace and the log's \
         margin, {} in a region of 8,192 blocks or more, and never less than the half.",
        grouped(2 * half),
        grouped(margin)
    ));
    page.states(
        "In simulation an owner of 7,142,858 objects on an EBS volume, under 300 changes a second and with every \
         request reading the half, ended both a request and one sent 22 s behind it `resumed-deadline` at some \
         instants of its passes",
    );
    let (paced, _) = crate::storage::AttachShape::pass_share(DeviceKind::Nvme);
    let paced = super::super::unit_ns(paced);
    page.states(&format!(
        "On an NVMe device a unit of such a pass comes each {} nanoseconds, so the two counts are {} and {}.",
        grouped(paced),
        grouped(super::super::ROLL_US * 1_000 / paced * unit_entries),
        grouped(ceiling_ns / paced * unit_entries)
    ));
    let walked = u64::from(crate::storage::AttachShape::walk_slots(DeviceKind::Nvme));
    let publication_ns = 70_000_000;
    let pass_ns = |entries: u64, turn_ns: u64| {
        let units = 1 + entries.div_ceil(unit_entries);
        units * paced + entries.div_ceil(walked) * turn_ns + publication_ns
    };
    let cap_ns = super::super::ROLL_US * 1_000;
    let on_volumes = [DeviceKind::Ebs, DeviceKind::Hdd].map(AttachShape::walk_slots);
    assert_eq!(on_volumes, [41, 41]);
    page.states(&format!(
        "The time of a pass that an exit waits for holds a turn of the owner for each {} key slots of its walk on `ebs` \
         and on `hdd`, and for each {walked} on `nvme`",
        on_volumes[0]
    ));
    let hundred_thousands = |turn_ns: u64| {
        let within = |entries: u64| pass_ns(entries, turn_ns) <= cap_ns;
        (largest(within, 1 << 20, 1 << 24) + 50_000) / 100_000
    };
    assert_eq!(
        (walked, pass_ns(10_004_160, 10_000) / 10_000_000),
        (410, 1_030)
    );
    assert_eq!([10_000, 100_000].map(hundred_thousands), [97, 80]);
    page.states(
        "on an NVMe device, whose walk visits 410 slots a turn of the owner there, some 9.7 million entries at a \
         turn of 10 microseconds and some 8.0 million at 100.",
    );
    page.states(
        "On a simulated NVMe device at a turn of 10 microseconds a request over 10,004,160 entries ended \
         `resumed-deadline`, and one over 8,010,064 ended planned.",
    );
    page.states(&format!(
        "a volume of more keys than {} bytes admit has no plan under an earlier build",
        grouped(ENGINE_BYTES)
    ));
    let least = standing_sizing(20 * GIB, 1_830_648, 20_000).unwrap_err();
    assert!(least.refusal.contains("requested: 268438896 }"), "{least}");
    page.states(
        "two builds of 27 and 28 December 2026 moved the charge that the plan's cases hold for one sizing from \
         268,438,792 to 268,438,800 and to 268,438,816 bytes, by 8 and by 16 bytes, and a \
         third took the 16 bytes off again, and a fourth, which paces the journal's seals, added 24, to \
         268,438,824",
    );
    let room_bytes = 1_u64 << 20;
    page.states(&format!(
        "Leave {} bytes above the `requested` that a refusal printed: that holds {} moves of 16 bytes",
        grouped(room_bytes),
        grouped(room_bytes / 16)
    ));

    let drive = 5_625_000_000_000 / unit * unit;
    let whole = sized(drive, 1024, 253_888);
    let payload = drive / unit - whole.layout.units;
    let bits = (u64::from(whole.layout.entries).div_ceil(64) + payload.div_ceil(64)) * 8;
    let recovery = planned(&configured(drive, 1024, 253_888, ENGINE_BYTES).unwrap());
    let input = recovery.storage.volume().recovery.input_bytes as u64;
    assert_eq!(input, bits + 2 * 262_144, "the guard and two windows");
    page.states(&format!(
        "A drive of {} bytes, the whole units of 5,625 GB, plans at 1,024 keys with a guard of {} bytes and \
         an engine charge of {} bytes.",
        grouped(drive),
        grouped(bits),
        grouped(whole.engine_charge as u64)
    ));
    let plans = |units: u64| Sizing::of(units * unit, 1024, 253_888, ENGINE_BYTES, None).is_ok();
    let widest = largest(plans, GIB / unit, (1 << 44) / unit) * unit;
    let wider = Sizing::of(widest + unit, 1024, 253_888, ENGINE_BYTES, None).unwrap_err();
    assert_eq!(wider.keys, ENGINE, "{wider}");
    page.states(&format!(
        "Under the absent `engine_bytes` a volume of {} bytes plans at 1,024 keys, and one of {} bytes more \
         is refused at the engine budget.",
        grouped(widest),
        grouped(unit)
    ));
    let hdd_entry = crate::host::recover_reach_tests::mapped(DeviceKind::Hdd);
    let on_hdd = |units: u64| {
        Sizing::on_kind(units * unit, 1024, 1_024, None, None, Some(&hdd_entry)).is_ok()
    };
    page.states(&format!(
        "On `hdd` the largest volume that plans at 1,024 keys under the absent key is {} bytes.",
        grouped(largest(on_hdd, GIB / unit, widest / unit) * unit)
    ));
    let most = most_keys(drive, 1024);
    let crowded = new_volume(drive, most, 1024).expect("the drive's most keys plan");
    assert!(crowded.allowance > BUDGET, "the guard lifts the allowance");
    page.states(&format!(
        "On that drive the absent key admits {} keys of 1,024 bytes, and the start's allowance there passes {} \
         bytes.",
        grouped(most),
        grouped(BUDGET as u64)
    ));
    let placed = 1_u64 << 37;
    assert!(Sizing::of(placed * unit, 1024, 253_888, 64 * GIB, None).is_ok());
    let past = Sizing::of((placed + 1) * unit, 1024, 253_888, 64 * GIB, None).unwrap_err();
    assert_eq!(past.keys, SIZING, "{past}");
    page.states(&format!(
        "The storage places at most {} units in a volume.",
        grouped(placed)
    ));

    let plan = planned(&configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap());
    let metadata = plan.storage.metadata_cap() as u64;
    let (one, two) = (EXTENT_PAYLOAD - metadata, EXTENT_PAYLOAD - metadata + 1);
    let entries = |object| sized(GIB, 1024, object).layout.entries;
    assert_eq!(entries(one), 1024 + 64 + 68);
    let larger = Sizing::of(GIB, 1024, two, ENGINE_BYTES, None).unwrap_err();
    assert_eq!(larger.keys, ["object_bytes"]);
    page.states(&format!(
        "The largest object an owner stores is {} bytes, metadata and body together,",
        grouped(EXTENT_PAYLOAD)
    ));
    page.states(&format!(
        "An `object_bytes` of {} leaves room for the {metadata} bytes of the metadata cap.",
        grouped(one)
    ));
    assert_eq!(sized(GIB, 1024, one).placed_bytes, EXTENT_PAYLOAD);
    page.states("The plan refuses a larger `object_bytes`, and its refusal names the limit.");
    let (unit, chunk) = (
        IO_UNIT as u64,
        plan.storage.record().layout(0, 1).chunk_len(),
    );
    let record = |body: u64| {
        let layout = plan
            .storage
            .record()
            .layout(0, u32::try_from(body).unwrap());
        (layout.header_bytes() as u64, layout.record_len())
    };
    let whole = (1..=unit).rev().find(|body| record(*body).1 <= unit);
    let whole = whole.expect("a body whose record is one unit");
    let (first, next) = (record(1).0, record(u64::from(chunk) + 1).0);
    assert_eq!((record(whole).1, record(whole + 1).1), (unit, unit + 1));
    page.states(&format!(
        "The header takes {} bytes and {} more for each {} bytes of metadata and body begun. So a body of {} bytes \
         with no metadata takes one unit of {} bytes, and one of {} takes two: where the volume's room and not its \
         slots is the limit, it holds half as many of such objects.",
        2 * first - next,
        next - first,
        grouped(u64::from(chunk)),
        grouped(whole),
        grouped(unit),
        grouped(whole + 1)
    ));

    let dataplane = plan.dataplane();
    let arena = dataplane.arena.validate().expect("the arena validates");
    let (backing, huge) = (arena.backing_len() as u64, arena.hugepage().bytes() as u64);
    assert_eq!((huge, backing % huge), (2 << 20, 0));
    let registrants = configured(GIB, 1024, 253_888, ENGINE_BYTES)
        .unwrap()
        .bounds
        .registrant_max();
    page.states(&format!(
        "a start budget of {} bytes",
        grouped(BUDGET as u64)
    ));
    let alone = configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap();
    assert_eq!(alone.clients.len(), 1);
    page.states(
        "It holds every other key of an owner's configuration at the values of an owner of one client, \
         so its exit status 0 judges the three values alone.",
    );
    let serving = plan.serving(
        Plane(Box::new(fresh_tests::plane())),
        alone.periods,
        crate::host::plan::tests::hosted(&plan, &std::rc::Rc::default()),
    );
    let headroom = serving.capture.map(|(_, headroom, _)| headroom.limit());
    assert_eq!(
        headroom,
        Some(BUDGET),
        "a second budget of the start's size"
    );
    page.states("for each tenure a second budget of the same size, the capture's headroom");
    page.states(&format!(
        "bound a role's charges at {} bytes together",
        grouped((example.engine_budget + 2 * BUDGET) as u64)
    ));
    let mut top = sized(GIB, 1_834_944, 1024);
    let start = on_aarch64(top.allowance);
    top.budgets -= (top.allowance - start) as u64;
    top.allowance = start;
    page.states(&format!(
        "at {} keys of {} bytes on 1 GiB the start's allowance is {} bytes and the three budgets hold {} bytes",
        grouped(1_834_944),
        grouped(1024),
        grouped(top.allowance as u64),
        grouped(top.budgets)
    ));
    assert_eq!(
        top.budgets,
        (top.engine_budget + top.allowance + top.headroom) as u64
    );
    page.states(&format!(
        "an arena of {} bytes, {} pages of 2 MiB at a `registrant_max` of {registrants}",
        grouped(backing),
        backing / huge
    ));
    let fullest = most_keys(64 * GIB, 1_024);
    let [below, first, middle, last] = [327_615, 327_616, 581_568, fullest].map(|keys| {
        let plan = new_plan(&configured(64 * GIB, keys, 1_024, ENGINE_BYTES).unwrap());
        let arena = plan.dataplane().arena.validate();
        arena.expect("the arena validates").backing_len() as u64 / huge
    });
    assert_eq!((below, last), (backing / huge, backing / huge));
    let most_pages = (327_616..=fullest).step_by(16_384).map(|keys| {
        let plan = new_plan(&configured(64 * GIB, keys, 1_024, ENGINE_BYTES).unwrap());
        let arena = plan.dataplane().arena.validate();
        arena.expect("the arena validates").backing_len() as u64 / huge
    });
    assert_eq!(
        most_pages.max(),
        Some(middle),
        "no count of keys takes more"
    );
    page.states(&format!(
        "On a volume of 64 GiB with objects of 1,024 bytes the arena takes {first} pages from 327,616 keys on, up to \
         {middle} where the owner holds more small puts, and {last} again at the most keys.",
    ));
    page.states(&format!(
        "The {} pages are the arena's alone.",
        backing / huge
    ));
    page.states(&format!(
        "`HOST_ROLES_MAX` gives it as {HOST_ROLES_MAX}, and `standbys_per_host_max` bounds the standby \
         entries at {STANDBYS_PER_HOST_MAX} by default"
    ));

    let (window, period, deadline, error) = (10_000_000_u64, 1_000_000_u64, 100_000_u64, 1_000_u64);
    let bounds =
        |window| crate::failover::bounds::Bounds::new(8, 2, window, deadline, period, error);
    let needed = period.max(deadline) + deadline + error;
    assert!(bounds(window).is_ok() && bounds(needed + 1).is_ok() && bounds(needed).is_err());
    assert_eq!(window, crate::failover::single_reach::WINDOW_MAX_US);
    let keyed = [
        ("window_us", window),
        ("report_period_us", period),
        ("report_deadline_us", deadline),
        ("clock_error_us", error),
    ];
    for (key, value) in keyed {
        page.states(&format!("| `{key}` | {} |", grouped(value)));
    }
    let floor = DEVICE_REPORT_PERIOD_FLOOR_US;
    page.states(&format!(
        "The loader refuses a period below {} (`DEVICE_REPORT_PERIOD_FLOOR_US` in \
         `crates/kestrike/src/host/config.rs`): twice the {} ms the plan takes for one Report's service \
         (`REPORT_SERVICE_US`), which holds an owner to {} Reports a second.",
        grouped(floor),
        REPORT_SERVICE_US / 1_000,
        1_000_000 / floor
    ));
    let refused = ConfigError::DeviceReportPeriod {
        key: crate::host::config::Key::Field("report_period_us"),
        value: floor - 1,
        floor,
    };
    page.states(&format!(
        "It refuses a `report_period_us` below {} by its key, its value and the floor: a file that states {} \
         ends the start with `the configuration is refused: {refused:?}`.",
        grouped(floor),
        grouped(floor - 1)
    ));
    page.states(&format!(
        "So a period of {}, the shortest that the loader takes, gives at most {} Reports a second, at rest and beside \
         hits.",
        grouped(floor),
        1_000_000 / floor
    ));
    page.states("| `retry_max` | 2 |");
    page.states(&format!(
        "A shard of single reach starts only at {} or below (`WINDOW_MAX_US` in \
         `crates/kestrike/src/failover/single_reach.rs`).",
        grouped(window)
    ));
    let guide = flat(&document("../../docs/agents/reconciler.md"));
    let repeated = format!(
        "\"owner\": {{ \"registrant_max\": 8, \"retry_max\": 2, \"window\": {window}, \"report_deadline\": \
         {deadline}, \"report_period\": {period}, \"clock_error\": {error} }}"
    );
    assert!(
        guide.contains(&repeated),
        "the reconciler's guide repeats: {repeated}"
    );
    let (report, status) = (report::MAX_LEN as u64, report::status::MAX_LEN as u64);
    for bound in [
        format!("of at most {} bytes, the longest report", grouped(report)),
        format!("`larger than {report} bytes`"),
        format!("A report is at most {} bytes (`MAX_LEN`", grouped(report)),
        format!(
            "a volume record encodes to at most {} bytes and a shard record to at most {SINGLE_REACH_LEN}.",
            grouped(VOLUME_MAX as u64)
        ),
        format!("at most {} bytes, the longest status", grouped(status)),
    ] {
        assert!(
            guide.contains(&bound),
            "the reconciler's guide states: {bound}"
        );
    }
    page.states(&format!(
        "ran under a window of {} and a Report period of {}, with a device that answers each command, a Report among \
         them, in the stated time for 30 s:",
        grouped(window),
        grouped(period)
    ));
    page.states(
        "| 1,000 | 1.0 ms | served through | | 1,000 | 1.1 ms | served to its window's end | | 100,000 | 2 ms | served \
         through | | 100,000 | 150 ms | served to its window's end |",
    );
    page.states(
        "So a lone failed view costs little more than 1 ms of reads, a second one behind it a view period, 50 ms \
         at a `view_us` of 50,000, and an outage of the table costs its own length and up to a view period more.",
    );
    // The table has to hold the whole sum, so the part of a unit rounds up.
    let asked_beside = (28 * 5 * 301 * 30 + 430 * 301_u64).div_ceil(30);
    page.states(&format!(
        "ask the table on average for `N x r x U + P x U / 30` write units a second, for `N` owners at `r` INVALIDATEs a second each on \
         pages of their own, `U` write units a page write and `P` pages of the starting shard. For the 28 owners of 5 \
         INVALIDATEs a second each, beside a start of 430 pages at 301 write units a page write, that is {} write \
         units a second. This is the demand on writes alone, and the start's reads come beside it",
        grouped(asked_beside)
    ));
    page.states(&format!(
        "An incomplete pass that the store held, by a throttled write or a read with no value, gets no further retry where \
         its check finds {} s with no page fenced, and the start then ends without serving.",
        FENCE_SPAN_US / 1_000_000
    ));

    let rated = Config {
        clients: (2..4).map(client).collect(),
        volume_iops: Some(64_000),
        volume_bytes_per_sec: Some(16_000 * 262_144),
        ..configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap()
    };
    let (rates, deadline) = (
        (
            rated.volume_iops.unwrap(),
            rated.volume_bytes_per_sec.unwrap(),
        ),
        rated.limits.report_timeout(),
    );
    let raised = Plan::of(&rated, CpuSet::empty(), None).expect("the stated rates plan");
    let shaped = raised.shaped();
    let shape = shaped.shape;
    page.states(&format!(
        "For an io2 volume of {} operations and {} bytes a second, under a `report_deadline_us` of {}, the \
         plan asks its driver for a table of {} commands: {} for reads, {} for writes, {} for the metadata \
         command and {} for the reservation commands.",
        grouped(rates.0),
        grouped(rates.1),
        grouped(deadline),
        shape.table_depth,
        shape.read_commands,
        shaped.write_commands,
        shape.metadata_commands,
        rated.limits.commands()
    ));
    let caps = &raised.owner;
    page.states(&format!(
        "It holds {} gets and {} puts, {} request slots, gives each of two clients {} slots of its own, {} of \
         them for its puts, and a session {} with the {} common gets.",
        shaped.gets,
        shaped.puts,
        caps.request_slots,
        caps.peer_requests,
        caps.put.peer_puts,
        caps.caps.slots,
        caps.common_gets
    ));
    page.states(&format!(
        "At most {} writes stand open at the device at once: the {} write slots and the metadata slot.",
        shaped.open_writes, shaped.write_commands
    ));
    let whole = Plan::of(
        &configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap(),
        CpuSet::empty(),
        None,
    );
    page.states(&format!(
        "a record of more than {} bytes leaves in write commands of {} bytes on this volume, each once its \
         own fragments are in and checked, and the one with the record's header leaves last.",
        grouped(u64::from(shape.write_join / 2)),
        grouped(shaped.read_buffer_bytes.into())
    ));
    let record = raised.storage.record().layout(0, 253_888);
    let fragments = record.record_len().div_ceil(u64::from(record.chunk_len()));
    let each = shaped.read_buffer_bytes / record.chunk_len();
    page.states(&format!(
        "A body of {} bytes arrives in {fragments} fragments, {each} to a command: its first write leaves with \
         fragment {} and its last with fragment {fragments}, where its one write would leave.",
        grouped(record.payload_len()),
        2 * each
    ));
    page.states(&format!(
        "a turn of the owner submits at most {} of them where one command carries a whole record and a turn \
         submits {}.",
        caps.put.commands,
        whole.expect("a plan of no rate").owner.put.commands
    ));
    let threads = |(operations, bytes): (u64, u64)| {
        let stated = Config {
            clients: rated.clients.clone(),
            volume_iops: Some(operations),
            volume_bytes_per_sec: Some(bytes),
            ..configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap()
        };
        let mapped = crate::host::recover_reach_tests::mapped(DeviceKind::Ebs);
        let cpus = CpuSet::from_cpus(&[1, 2]).expect("two CPUs beside the owner's");
        let plan = Plan::starting(&stated, cpus, Some(&mapped)).expect("the rates plan");
        plan.body_check_cpus().len()
    };
    let unaided = 2_980_u64;
    let least = AttachShape::BODY_CHECK_OPERATIONS;
    assert_eq!(
        [
            (least, unaided * 1_000_000),
            (least, unaided * 1_000_000 + 1),
            (least - 1, rates.1),
            (least, rates.1),
        ]
        .map(threads),
        [0, 1, 0, 1]
    );
    page.states(&format!(
        "an owner of an `ebs` volume with stated rates above {} bytes and of at least {} operations a second asks \
         one more",
        grouped(unaided * 1_000_000),
        grouped(least)
    ));
    page.states(&format!(
        "An owner whose file states more than {} bytes and at least {} operations a second checks the bodies of its \
         uploads and of its hits on one thread beside its own",
        grouped(unaided * 1_000_000),
        grouped(least)
    ));
    page.states("Else the plan leaves the checks to the owner's own thread.");
    page.states(&format!(
        "The plan asks a second thread for the checks of the bodies where the file states more than {} bytes and at least \
         {} operations a second.",
        grouped(unaided * 1_000_000),
        grouped(least)
    ));
    assert_eq!(rates.1, 4_194_304_000);
    let marks = raised.storage.volume().maintenance;
    let marks = marks.expect("the rated plan's watermarks");
    let waited = rates.1 * 172 / 1_000;
    let kept = raised.storage.geometry().payload_units() / 32;
    assert!(kept < waited / 4_096, "{kept}");
    page.states(&format!(
        "It keeps free what its stated bytes fill in 172 ms: 40 ms until a step of the store is asked and three \
         calls of a store of 44 ms, the one that is out, the view or publication that goes next and the step's \
         own. Those are {} bytes, which are {} units and {} objects of \
         68,400 bytes, and at most one part in 32 of the volume's \
         own units and object slots, {} units on this volume of 1 GiB. Its retired allowance is {} units and \
         its low-unit mark {}.",
        grouped(waited),
        grouped(waited / 4_096),
        grouped(waited / 68_400),
        grouped(kept),
        grouped(marks.retired_units),
        grouped(marks.low_units)
    ));
    let start = mapped_plan(&rated, DeviceKind::Ebs)
        .storage
        .volume()
        .maintenance;
    let start = start.expect("the start's watermarks");
    // One part in 16 of this payload, 16,119 units, in the place of one in 32.
    assert_eq!(start.retired_units - marks.retired_units, 16_119 - kept);
    page.states(&format!(
        "These two are of a plan that maps no device, and so is each mark of this section that names no mapped \
         volume. An owner's start over its mapped volume keeps at the least what it keeps \
         with no rate stated: on this volume an allowance of {} units and a mark of {}.",
        grouped(start.retired_units),
        grouped(start.low_units)
    ));
    let wide = Config {
        volume_iops: Some(64_000),
        volume_bytes_per_sec: Some(4_000_000_000),
        ..configured(21 * GIB, 200_000, 253_888, ENGINE_BYTES).unwrap()
    };
    let held = Plan::of(&wide, CpuSet::empty(), None).expect("the rated plan over 21 GiB");
    let wide_marks = held.storage.volume().maintenance;
    let wide_marks = wide_marks.expect("its watermarks");
    let charge = held.storage.largest_geometry().total_units();
    let put = held.owner.put;
    let promised = u64::from(put.puts - put.small_puts) * charge + u64::from(put.small_puts) * 4;
    let removes = 2 * 55 * charge + 1;
    let units = wide_marks.low_units - promised - 1 - removes;
    let share = (200_000 + 64) / 1_024;
    let slots = wide_marks.min_free_slots - share;
    let objects = 4_000_000_000_u64 * 172 / 1_000 / 68_400;
    let removed = 108_000 * 172 / 1_000_u64;
    assert_eq!((share, slots, objects), (195, 7_016, 10_058));
    assert!(put.small_puts > 0);
    page.states(&format!(
        "The free-slot mark holds the rest's slots above its share of the slots where that passes the slots \
         above the keys: one slot for each object of the rest. In a plan with small places it is one for each \
         unit of it, up to the {} removals of an owner that takes 108,000 fills a second, and at most one slot \
         in 32 or the {} slots above the keys where those are more. At {} stated bytes a second the \
         figures are {} bytes, {} units and {} objects, and a volume of 21 GiB or more holds the units whole: \
         {} fewer objects of 253,888 bytes rest on it for that room alone. A plan of 200,000 keys there holds small places, so its \
         free-slot mark is {}, the share of {share} and {} slots.",
        grouped(removed),
        grouped(slots as u64),
        grouped(4_000_000_000),
        grouped(4_000_000_000 * 172 / 1_000),
        grouped(units),
        grouped(objects),
        grouped(units / charge),
        grouped(wide_marks.min_free_slots as u64),
        grouped(slots as u64)
    ));
    let less = [300_000, 956_874].map(|keys| {
        let of = |rates| Sizing::of(64 * GIB, keys, 253_888, None::<u64>, rates).unwrap();
        let (bare, stated) = (of(None), of(RATES));
        (stated.delta_blocks, bare.rest - stated.rest)
    });
    assert_eq!(less, [(65_539, 823), (262_147, 3_954)]);
    page.states(&format!(
        "Where the same rates lay out a longer delta region ([The delta region of a volume](#the-delta-region-of-a-volume)), \
         its units come from the payload as well: on 64 GiB {} fewer rest at 300,000 keys, over {} delta blocks, and \
         {} at 956,874, over {}.",
        grouped(less[0].1),
        grouped(less[0].0),
        grouped(less[1].1),
        grouped(less[1].0)
    ));
    let least = 320_u64 * 262_144;
    page.states(&format!(
        "A plan with no stated rate keeps what {} bytes a second fill in 80 ms, {} units and {} objects, under \
         the same bound of one part in 32.",
        grouped(least),
        grouped(least * 80 / 1_000 / 4_096),
        least * 80 / 1_000 / 68_400
    ));
    let kept_ms = crate::storage::Rest::KEPT_WAIT_MS;
    let mapped = AttachShape::rest_over(DeviceKind::Ebs, kept_ms, u64::MAX, usize::MAX);
    page.states(&format!(
        "A stated rate raises what an owner keeps free with none stated and never lowers it, units and slots each. A \
         mapped `ebs` volume therefore keeps {} units, or one part in 16 of its payload where that is less, under every rate \
         below {} bytes a second. Where its file \
         states none, the volume can be of any speed, and its owner keeps what 4,000,000,000 bytes a second retire in 172 ms: {} \
         units and {} objects, at most one part in 16.",
        grouped(mapped.units),
        grouped((mapped.units * 4_096 * 1_000).div_ceil(172)),
        grouped(mapped.units),
        grouped(mapped.slots as u64)
    ));
    let held = AttachShape::rest(DeviceKind::Ebs, u64::MAX, usize::MAX);
    let small = 10 * GIB / 4_096;
    assert_eq!((held.units * 1_000 + small / 2) / small, 30);
    page.states(&format!(
        "in simulation a volume of 10 GiB that kept {} units, 3 in 100 of its units, found fewer keys than one that \
         kept none",
        grouped(held.units)
    ));
    let full = Config {
        volume_iops: Some(256_000),
        volume_bytes_per_sec: Some(4_194_304_000),
        ..configured(64 * GIB, 956_874, 241_059, ENGINE_BYTES).unwrap()
    };
    let full = Plan::of(&full, CpuSet::empty(), None).expect("the plan of a full table");
    let full_marks = full.storage.volume().maintenance.expect("its watermarks");
    let entries = 956_874 + 64 + 7_016_u64;
    let (before, room) = (934 + 7_016_u64, 4_194_304_000_u64 / 4_096 * 92 / 1_000);
    let payload = full.storage.geometry().payload_units();
    let fewer = full_marks.min_free_slots as u64 - before;
    let rested = entries - before;
    let in_10_000 = |part: u64, whole: u64| (part * 10_000 + whole / 2) / whole;
    assert_eq!(
        (in_10_000(fewer, rested), in_10_000(room, payload)),
        (121, 57)
    );
    page.states(&format!(
        "That room has a cost and a limit. An owner of 956,874 keys that states 4,194,304,000 bytes a second \
         rests {} fewer objects than with a room of 80 ms where its slots bind, 12.1 in 1,000. Where its units \
         bind it has {} fewer, 5.7 in 1,000 of the payload of a volume of 64 GiB.",
        grouped(fewer),
        grouped(room)
    ));
    // The client host page states what such a session takes of a client: its slots, and its gets among them.
    let client_page = document("../../docs/client-host.md");
    let two = &raised.owner;
    let session = format!(
        "{} for an io2 volume of 32,000 operations a second or more on a driver that keeps {} commands, {} of them a \
         client's gets.",
        two.caps.slots,
        shape.table_depth,
        two.caps.slots - two.put.peer_puts
    );
    assert!(
        flat(&client_page).contains(&session),
        "the client host page states: {session}"
    );
    let pools = raised
        .dataplane()
        .arena
        .validate()
        .expect("the rated arena validates");
    let backed = pools.backing_len() as u64;
    assert_eq!(backed % huge, 0);
    let count = |kind| pools.pool(kind).count;
    let read = pools.pool(crate::storage::PoolKind::ReadResponse);
    page.states(&format!(
        "Its arena holds {} read buffers of {} bytes and {} write buffers of {} bytes, {} maintenance \
         buffers and {} receive buffers: {} bytes, {} pages of 2 MiB.",
        grouped(u64::from(read.count)),
        grouped(u64::from(read.buffer_len)),
        count(crate::storage::PoolKind::ReceiveWrite),
        grouped(u64::from(shape.buffer_bytes)),
        count(crate::storage::PoolKind::Maintenance),
        grouped(u64::from(count(crate::storage::PoolKind::PacketReceive))),
        grouped(backed),
        backed / huge
    ));
    let parts = shape.buffer_bytes / read.buffer_len;
    let read_part = read.buffer_len;
    assert_eq!(
        u128::from(rates.0) * u128::from(shape.buffer_bytes) / u128::from(rates.1),
        u128::from(parts)
    );
    page.states(&format!(
        "This volume's {} operations are {parts} for each {} of its {} bytes, so its {} MiB of read \
         buffers are {} of {} bytes and a read holds {} commands ahead of its first",
        grouped(rates.0),
        grouped(u64::from(shape.buffer_bytes)),
        grouped(rates.1),
        (u64::from(read.count) * u64::from(read.buffer_len)) >> 20,
        grouped(u64::from(read.count)),
        grouped(u64::from(read.buffer_len)),
        shape.read_ahead
    ));
    let fast = Config {
        volume_iops: Some(256_000),
        ..rated.clone()
    };
    let fast = Plan::of(&fast, CpuSet::empty(), None).expect("the sizing plans");
    // 1 MiB a turn in write commands of 65,536 bytes, whatever the length of a read command.
    assert_eq!(fast.owner.put.commands, 16);
    let fast = fast.shaped();
    let most = fast.shape.read_ahead + 1;
    let fine = shape.buffer_bytes / u32::from(most);
    assert_eq!((most, fast.shape.read_commands / u32::from(most)), (8, 16));
    page.states(&format!(
        "A volume of 256,000 operations and the same bytes has 16 for each 262,144. A read there holds {} commands \
         ahead of its first, over the same {} buffers. A record of more than {} bytes, which reaches its fourth \
         buffer, leaves in commands of {} bytes, the largest object in eight. Every shorter one leaves as on the \
         volume above. Sixteen such reads take the {} read commands",
        fast.shape.read_ahead,
        grouped(u64::from(fast.read_buffers)),
        grouped(3 * u64::from(fast.read_buffer_bytes)),
        grouped(u64::from(fine)),
        fast.shape.read_commands
    ));
    page.states("holds 241,664 bytes in a slot for 65,536.");
    page.states("On a volume that states 172,856 operations a second or more, and whose two rates afford eight, a put");
    page.states(
        "On an `io2` volume of 256,000 operations, at nine tenths of its rate with one put in twenty requests of four \
         sizes, the 99th percentile of a put was lower with every large put in eight than in four. With puts alone at \
         that rate it was higher in eight: eight fill the write slots, so the count of open writes decides.",
    );
    let few = AttachShape::facts(DeviceKind::Ebs).few_cut(
        fast.shape.read_ahead,
        fast.shape.buffer_bytes,
        fast.read_buffer_bytes,
    );
    let few = few.expect("a fast volume takes the word");
    assert_eq!(few.parts, 8);
    page.states(&format!(
        "a put of such a record that finds at most {} other write commands open leaves in eight: commands of {} \
         bytes, each in a write slot of its own.",
        few.others,
        grouped(u64::from(shape.buffer_bytes / few.parts))
    ));
    page.states(&format!(
        "Beside {} or more, or with fewer than eight slots free, the put leaves in four.",
        few.others + 1
    ));
    let of = few.whole_of.expect("the row of ebs states it");
    page.states(&format!(
        "leaves in one command in place of four: where at most one in {of} of the owner's write slots is free, {} of its \
         {}, and the volume's score of full time stands at {} or more. Each turn of the owner that begins with that few \
         slots free adds to the score {} times the microseconds since the turn before it, each other turn takes them away \
         once, and one turn counts {} of them at the most. The score stays between 0 and {}. So where neither end cuts a \
         turn short, it rises while more than one part in {} of the counted time begins full, falls under that part and \
         keeps its place at it. It moves over a pause of the owner as over {} microseconds.",
        fast.open_writes / of,
        fast.open_writes,
        grouped(FULL_FROM_US),
        FULL_PART - 1,
        grouped(FULL_STEP_US),
        grouped(FULL_MOST_US),
        FULL_PART,
        grouped(FULL_STEP_US)
    ));
    let lone = AttachShape::facts(DeviceKind::Hdd).few_writes;
    let lone = lone.expect("the row of hdd states it");
    assert_eq!((lone.others, lone.parts), (0, 8));
    page.states(&format!(
        "A write that finds no other open at the device leaves in up to 8: parts of {} bytes and a shorter last one",
        grouped(u64::from(AttachShape::expected_grant(DeviceKind::Hdd) / lone.parts))
    ));
    page.states(&format!(
        "The 4 further commands of the one write in 8 stand in the room of the reads, of which at most {} leave in 8 parts \
         at once.",
        AttachShape::whole_beside(DeviceKind::Hdd).unwrap()
    ));
    // Each body behind its header of 108 bytes and 4 a window, to the end of its last block of 512 bytes.
    let read = [8_192_u64, 8_704, 15_872, 241_664];
    let hits = rates.1 * 9 / 10 * 4 / read.iter().sum::<u64>();
    let asked = |part: u32| {
        let commands = read.iter().map(|len| len.div_ceil(u64::from(part)));
        commands.sum::<u64>() * hits / 4
    };
    let (eight, four) = (asked(fine), asked(read_part));
    let mean = |asked: u64| u64::from(fast.shape.read_commands) * 100_000 / asked;
    assert_eq!((mean(eight), mean(four)), (84, 132));
    page.states(&format!(
        "at nine tenths of that volume ask {} read commands a second, so the {} carry them while a command takes 0.{} \
         ms in the mean. Cut in four they ask {}, and 1.{} ms.",
        grouped(eight / 100 * 100),
        fast.shape.read_commands,
        mean(eight),
        grouped(four / 100 * 100),
        mean(four) - 100
    ));
    // The puts follow the volume's free slots: the 1,024 keys above keep 64 slots free, and 98,240 keys keep 96.
    let free = |plan: &Plan| {
        u64::from(
            plan.grant()
                .free_slots
                .expect("the plan states its free slots"),
        )
    };
    // The slots a put counts are those of the keys and the spare ones; those above them wait for removals.
    let slots = |keys_max: u64| keys_max + u64::from(crate::storage::HostGrant::SPARE_SLOTS);
    let keyed = |keys_max: u64| Config {
        keys_max,
        ..rated.clone()
    };
    let planned = |config: &Config| standing(config).expect("the sizing plans");
    let wide = planned(&keyed(98_240));
    let (wider, wide_caps) = (wide.shaped(), &wide.owner);
    page.states(
        "Here a volume's slots are those of its keys and its spare ones: the slots above them wait for removals \
         and back no put.",
    );
    page.states(&format!(
        "The plan holds one put for each two object slots that the volume keeps free, {} at the most, and a \
         volume keeps free the larger of its {} spare slots and one slot in {}.",
        crate::storage::PUTS_MAX,
        slots(1_024) - 1_024,
        grouped(slots(98_240) / free(&wide))
    ));
    page.states(&format!(
        "The figures above are those of a volume of 1,024 keys, which keeps {} slots free and so holds {} puts.",
        free(&raised),
        shaped.puts
    ));
    page.states(&format!(
        "A volume of {} slots, {} keys, keeps {} free and takes {} puts.",
        grouped(slots(98_240)),
        grouped(98_240),
        free(&wide),
        wider.puts
    ));
    page.states(&format!(
        "Its table is {} commands: {} for reads, {} for writes, {} for the metadata command and {} for the \
         reservation commands, since its {} puts take {} of the {} write buffers and leave the write commands \
         the other {}.",
        wider.shape.table_depth,
        wider.shape.read_commands,
        wider.write_commands,
        wider.shape.metadata_commands,
        rated.limits.commands(),
        wider.puts,
        wider.puts,
        wider.write_buffers,
        wider.write_buffers - wider.puts
    ));
    page.states(&format!(
        "It holds {} request slots, gives each of two clients {} slots of its own, {} of them for its puts, \
         and a session {} with the {} common gets, and at most {} writes stand open at the device at once.",
        wide_caps.request_slots,
        wide_caps.peer_requests,
        wide_caps.peer_put_reserve,
        wide_caps.caps.slots,
        wide_caps.common_gets,
        wider.open_writes
    ));
    let wide_session = format!(
        "Over a volume of {} slots the session holds {}, {} of them a client's puts.",
        grouped(slots(98_240)),
        wide_caps.caps.slots,
        wide_caps.put.peer_puts
    );
    assert!(
        flat(&client_page).contains(&wide_session),
        "the client host page states: {wide_session}"
    );
    let wide_pools = wide.dataplane().arena.validate();
    let wide_pools = wide_pools.expect("the arena of 48 puts validates");
    let wide_backed = wide_pools.backing_len() as u64;
    let receive = crate::storage::PoolKind::PacketReceive;
    page.states(&format!(
        "Its arena holds {} receive buffers where the smaller volume's holds {}: {} bytes, {} pages of 2 MiB.",
        grouped(u64::from(wide_pools.pool(receive).count)),
        grouped(u64::from(count(receive))),
        grouped(wide_backed),
        wide_backed / huge
    ));
    let fastest = |operations| {
        planned(&Config {
            volume_iops: Some(operations),
            ..keyed(98_240)
        })
    };
    let from = 172_856;
    let (fast, held) = (fastest(from), fastest(from).shaped());
    assert_eq!(fastest(from - 1).shaped(), wide.shaped());
    let fast_backed = fast
        .dataplane()
        .arena
        .validate()
        .expect("the arena validates");
    let fast_backed = fast_backed.backing_len() as u64;
    page.states(&format!(
        "From {} stated operations a second on the owner holds a write command for each slot that its reads leave: \
         over these {} slots its table is the {} commands of the driver's queue, {} of them for its writes, at most \
         {} writes stand open at the device at once, and its arena holds {} write buffers, {} bytes, {} pages of 2 MiB.",
        grouped(from),
        grouped(slots(98_240)),
        fast.depth(),
        held.write_commands,
        held.open_writes,
        held.write_buffers,
        grouped(fast_backed),
        fast_backed / huge
    ));
    let small_arenas = [600_000, most_keys(64 * GIB, 1_024)].map(|keys| {
        [16_000, 64_000, 256_000].map(|operations| {
            let config = Config {
                volume_iops: Some(operations),
                volume_bytes_per_sec: rated.volume_bytes_per_sec,
                ..configured(64 * GIB, keys, 1_024, None).unwrap()
            };
            let plan = new_plan(&config);
            let arena = plan.dataplane().arena.validate();
            arena.expect("the arena validates").backing_len() as u64 / huge
        })
    });
    assert_eq!(small_arenas[0], small_arenas[1]);
    page.states(&format!(
        "An owner of more keys also holds small puts and takes more pages: over 600,000 keys of 1,024 bytes \
         on 64 GiB {} at 16,000 operations a second, {} at 64,000 and {} at 256,000, and as many at that volume's \
         most keys.",
        small_arenas[0][0], small_arenas[0][1], small_arenas[0][2]
    ));
    let (reads, metadata) = (held.shape.read_commands, held.shape.metadata_commands);
    let reserved = u32::from(fast.depth()) - reads - metadata - held.write_commands;
    page.states(&format!(
        "The {} are what the queue holds beside the {reads} reads, the metadata command and the {reserved} \
         reservation commands.",
        held.write_commands
    ));
    page.states(
        "On a full `io2` volume of 256,000 operations a second, at nine tenths of its rate over objects of four \
         sizes, the 99th percentile of a put was higher with 48 write commands than with 61, one run each.",
    );
    // The first volume that keeps more than its spare slots free for a put: 66 slots, for 33 puts.
    let step = 2 * slots(98_240) / free(&wide);
    let rising = u64::from(shaped.puts + 1) * step;
    let puts = |slots: u64| planned(&keyed(slots - 64)).shaped().puts;
    assert_eq!(
        (puts(rising - 1), puts(rising)),
        (shaped.puts, shaped.puts + 1)
    );
    page.states(&format!(
        "From {} slots on a volume keeps more than its {} spare slots free, and the count rises with them, a \
         put for each {} slots, to the {} of {} slots.",
        grouped(rising),
        free(&raised),
        grouped(step),
        wider.puts,
        grouped(slots(98_240))
    ));
    // A table that leaves the writes fewer commands than the free slots back puts.
    let at = |operations: u64, keys_max: u64| {
        planned(&Config {
            volume_iops: Some(operations),
            ..keyed(keys_max)
        })
    };
    let fewer = |operations: u64| at(operations, 98_240).shaped().puts < wider.puts;
    let least = largest(fewer, 16_000, 64_000) + 1;
    let (tabled, needed, slow) = (at(least, 98_240), at(16_000, 98_240), at(3_000, 98_240));
    assert_eq!(tabled.depth(), wide.depth());
    page.states(&format!(
        "The {} puts take a table of {} commands, which the need below gives a volume of {} operations a \
         second or more.",
        wider.puts,
        tabled.depth(),
        grouped(least)
    ));
    assert_eq!(at(16_000, 1_024).shaped().puts, needed.shaped().puts);
    page.states(&format!(
        "A volume of {} operations a second holds a table of {} commands, with {} commands for its writes, \
         and it holds {} puts at every count of free slots.",
        grouped(16_000),
        needed.depth(),
        needed.shaped().write_commands,
        needed.shaped().puts
    ));
    page.states(&format!(
        "A volume of {} operations a second holds a table of {} commands, {} of them for its writes, and {} \
         puts.",
        grouped(3_000),
        slow.depth(),
        slow.shaped().write_commands,
        slow.shaped().puts
    ));
    // The small puts beside a rated plan's puts: none over the 96 free slots that its 48 puts take.
    let all = AttachShape::facts(DeviceKind::Ebs).puts_all.unwrap();
    let small = |operations: u64, slots: u64| at(operations, slots - 64).shaped().small_puts;
    let from = |operations: u64, places: u32| {
        largest(|slots| small(operations, slots) < places, 98_304, 1 << 20) + 1
    };
    page.states(&format!(
        "A plan that states its rates holds them beside its puts, one for each two free slots past the {} \
         spare ones and past those its puts take, up to {all} puts in all.",
        free(&raised)
    ));
    assert_eq!(wider.small_puts, 0);
    page.states(&format!(
        "Beside the {} puts of the driver's whole queue that is none on a volume of {} slots, which keeps {} \
         free, 2 from {} slots on and {} from {} slots on.",
        wider.puts,
        grouped(slots(98_240)),
        free(&wide),
        grouped(from(64_000, 2)),
        all - wider.puts,
        grouped(from(64_000, all - wider.puts))
    ));
    page.states(&format!(
        "Beside the {} puts of a volume of {} operations a second it is {} on a volume of {} slots and {} \
         from {} slots on.",
        needed.shaped().puts,
        grouped(16_000),
        needed.shaped().small_puts,
        grouped(slots(98_240)),
        all - needed.shaped().puts,
        grouped(from(16_000, all - needed.shaped().puts))
    ));
    let fast = |operations: u64, bytes: u64| {
        let config = Config {
            volume_iops: Some(operations),
            volume_bytes_per_sec: Some(bytes),
            ..keyed(1_000_000)
        };
        planned(&config)
    };
    let beside_gets = |plan: &Plan| {
        let (owner, clients) = (&plan.owner, plan.peers.len() as u32);
        (owner.caps.slots - owner.follow.peer_followers, clients)
    };
    let (operations, bytes) = super::super::OUTRUN;
    let (each, clients) = beside_gets(&fast(operations, bytes));
    let (full_operations, full_bytes) = super::super::FULL;
    let one_fragment = u64::from(crate::net::FRAGMENT_LEN) - super::super::METADATA_CAP as u64;
    let small = |object_bytes, keys| {
        let config = Config {
            object_bytes,
            volume_iops: Some(full_operations),
            volume_bytes_per_sec: Some(full_bytes),
            ..keyed(keys)
        };
        beside_gets(&planned(&config)).0
    };
    let full = small(one_fragment, 1_000_000);
    assert_eq!(small(one_fragment + 1, 1_000_000), each);
    let fewer = |slots| small(one_fragment, slots - 64) < full;
    let whole = largest(fewer, 98_304, 1 << 20) + 1;
    assert_eq!(clients, 2);
    let places = fast(256_000, 4_194_304_000).owner.put.peer_puts;
    page.states(&format!(
        "Where a file states {} operations and {} bytes a second or more, a put past a count only waits, at \
         the volume or at the owner's thread. There the slots of all sessions hold {} puts beside their gets, \
         {each} for each of two clients, while the owner keeps {places} places for the puts of each. From {} \
         operations and {} bytes a second on, one command for each put that the owner's thread takes, they hold \
         at most {} where `object_bytes` is {} or less, which one fragment carries with its metadata: {full} \
         for each of two clients. A volume under {} slots has fewer small places than that: it holds as many puts as its \
         clients have small places, and {} at the least. A client holds the whole puts of an even share of that \
         count and no more than its own places, so all of them can hold fewer. With a larger \
         `object_bytes` they hold {} at every such rate, since a put of a large body takes the thread for several small ones.",
        grouped(operations),
        grouped(bytes),
        each * clients,
        grouped(full_operations),
        grouped(full_bytes),
        full * clients,
        grouped(one_fragment),
        grouped(whole),
        each * clients,
        each * clients
    ));
    page.states(&format!(
        "Where the file states {} operations and {} bytes a second or more, they hold at most {} in all with \
         an `object_bytes` of {} or less and at most {} with a larger one, whatever size the bodies then have",
        grouped(full_operations),
        grouped(full_bytes),
        full * clients,
        grouped(one_fragment),
        each * clients
    ));
    page.states(
        "On a simulated volume of 256,000 operations a second the first count published more puts of 1,000 bytes a \
         second than the second, with 1, 2, 4 and 16 clients.",
    );
    // A driver that keeps 48 of the commands asked: the rule's result under its own queue, as the serving gate
    // derives it.
    let small = crate::storage::DriverGrant {
        queue: 48,
        transfer: shape.buffer_bytes,
        report: Some(crate::storage::ReportShare::of(rated.limits)),
    };
    let kept =
        crate::storage::AttachShape::derive(Some(DeviceKind::Ebs), &small, 8192, &raised.grant());
    let kept = kept.expect("a driver of 48 commands");
    assert_eq!(
        (kept.read_buffers, kept.write_buffers),
        (shaped.read_buffers, shaped.write_buffers),
        "the same arena"
    );
    page.states(&format!(
        "Where the driver keeps {} of them, the same owner attaches once and serves over the same arena with \
         a table of {}: {} reads and {} writes, {} gets and {} puts.",
        small.queue,
        kept.shape.table_depth,
        kept.shape.read_commands,
        kept.write_commands,
        kept.gets,
        kept.puts
    ));
    let slower = Config {
        volume_iops: Some(4_000),
        volume_bytes_per_sec: Some(125 << 20),
        ..rated.clone()
    };
    let bound = Plan::of(&slower, CpuSet::empty(), None).expect("a gp3 volume plans");
    let command = u64::from(bound.shaped().shape.buffer_bytes);
    page.states(&format!(
        "A volume of {} operations and {} bytes a second ends {} commands of {} bytes in those {} ms, and its \
         table is {}.",
        grouped(slower.volume_iops.unwrap()),
        grouped(slower.volume_bytes_per_sec.unwrap()),
        bound.depth(),
        grouped(command),
        (rated.limits.report_timeout() / 2 - REPORT_SERVICE_US) / 1_000,
        bound.depth()
    ));
    assert_eq!(REPORT_SERVICE_US, 5_000);
    page.states(
        "The 5 ms are a constant of the code (`REPORT_SERVICE_US` in \
         `crates/kestrike/src/storage/device/shape.rs`). Each Report that was read on an idle `io2` volume returned \
         inside them, and the provider guarantees no such time.",
    );
    let stating = |operations: u64, bytes: u64| {
        let config = Config {
            volume_iops: Some(operations),
            volume_bytes_per_sec: Some(bytes),
            ..rated.clone()
        };
        Plan::of(&config, CpuSet::empty(), None).map(|plan| plan.depth())
    };
    let short = Config {
        limits: ReservationLimits::new(16, RESERVATION_COMMANDS, 2 * REPORT_SERVICE_US, 200_000)
            .unwrap(),
        ..rated.clone()
    };
    let refused = Plan::of(&short, CpuSet::empty(), None)
        .map(drop)
        .unwrap_err();
    assert!(
        refused.to_string().contains("ends 0 commands in half"),
        "{refused}"
    );
    page.states(&format!(
        "Under the deadline of {} ms the table has {} ms, and under a deadline of {} ms or less it has none, \
         so the plan refuses every stated rate there.",
        rated.limits.report_timeout() / 1_000,
        (rated.limits.report_timeout() / 2 - REPORT_SERVICE_US) / 1_000,
        2 * REPORT_SERVICE_US / 1_000
    ));
    let most = rated.volume_bytes_per_sec.unwrap();
    assert_eq!(RATE_NEED_US, 6_000);
    let needed = Config {
        volume_iops: Some(16_000),
        ..rated.clone()
    };
    let needed = Plan::of(&needed, CpuSet::empty(), None).expect("a volume of 16,000 operations");
    let held = needed.shaped();
    page.states(&format!(
        "A volume of {} operations and {} bytes a second takes a table of {} commands: {} for reads and {} \
         for writes, {} gets and {} puts.",
        grouped(16_000),
        grouped(most),
        held.shape.table_depth,
        held.shape.read_commands,
        held.write_commands,
        held.gets,
        held.puts
    ));
    let (queue, floor) = (raised.depth(), AttachShape::EBS.table_depth);
    assert_eq!(
        (stating(32_000, most), stating(31_999, most)),
        (Ok(queue), Ok(queue - 1)),
        "the least operations that take the driver's queue"
    );
    assert_eq!(
        (stating(2_834, most), stating(2_833, most)),
        (Ok(floor + 1), Ok(floor)),
        "the most operations that keep the table of no stated rate"
    );
    page.states(&format!(
        "A volume of {} operations a second or more takes the {} commands of the driver's queue, and one \
         of {} or fewer the {} of an owner with no stated rate.",
        grouped(32_000),
        queue,
        grouped(2_833),
        floor
    ));
    page.states(
        "The 6 ms are a constant of the code (`RATE_NEED_US` in `crates/kestrike/src/storage/device/shape.rs`): `io2` \
         volumes of 16,000 operations a second reached that rate in large commands with fewer open than the table \
         holds. The provider guarantees no such depth.",
    );
    page.states(
        "Beside a full table of the plan's shape each Report that was read, at stated rates from 356 to 32,000 \
         operations a second, returned inside half the deadline, and at 356 it left the least room. The provider \
         guarantees no such time.",
    );
    page.states(
        "on one such volume a Report behind a nearly full table waited past half the deadline \
         and returned inside the whole.",
    );
    // The least rates that plan: one operation or one byte a second fewer is refused.
    let today = AttachShape::EBS.table_depth;
    let least = (1_u64..).find(|&rate| stating(rate, most).is_ok()).unwrap();
    assert_eq!(stating(least, most), Ok(today));
    assert!(stating(least, least * command - 1).is_err() && stating(least - 1, most).is_err());
    assert_eq!(stating(u64::from(u32::MAX), least * command), Ok(today));
    page.states(&format!(
        "A rate whose bound is under the table of an owner with no stated rate is refused at the plan, with \
         both numbers: under that deadline the least rates that plan are {} operations and {} bytes a second, \
         which end the {} commands of that table.",
        grouped(least),
        grouped(least * command),
        today
    ));
    let unstated = configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap();
    let today = Plan::of(&unstated, CpuSet::empty(), None).expect("no rate plans");
    page.states(&format!(
        "With neither key the plan is the one this page states above: a table of {} commands, {} gets and \
         {} puts.",
        today.depth(),
        today.shaped().gets,
        today.shaped().puts
    ));
    // The rated plan keeps free the units its 32 puts place, and refuses a volume that holds no object of the
    // largest size beside them. The least volume it admits is searched in steps of one unit.
    let low = |plan: &Plan| {
        let marks = plan.storage.volume().maintenance;
        marks.expect("the plan's watermarks").low_units
    };
    let over = |config: &Config, bytes: u64| {
        let sized = Config {
            volume_bytes: bytes,
            ..config.clone()
        };
        Plan::of(&sized, CpuSet::empty(), None)
    };
    let (mut refused, mut least) = (0, GIB);
    while least - refused > IO_UNIT as u64 {
        let middle = (refused + least) / 2 / IO_UNIT as u64 * IO_UNIT as u64;
        match over(&rated, middle) {
            Ok(_) => least = middle,
            Err(_) => refused = middle,
        }
    }
    let small = over(&rated, refused).expect_err("a volume under the rated plan's least");
    assert_eq!(small.keys, ["volume_bytes", "keys_max", "object_bytes"]);
    assert!(over(&unstated, refused).is_ok(), "no rate plans the volume");
    assert!(low(&today) < low(&raised), "the rated plan keeps more free");
    page.states(&format!(
        "its low-unit mark is {} units, {} bytes.",
        grouped(low(&raised)),
        grouped(low(&raised) * IO_UNIT as u64)
    ));
    page.states(&format!(
        "With 1,024 keys and objects of 253,888 bytes that is a volume under {} bytes.",
        grouped(least)
    ));
    let retired = |plan: &Plan| {
        let marks = plan.storage.volume().maintenance;
        marks.expect("the plan's watermarks").retired_units
    };
    page.states(&format!(
        "A plan of {} puts keeps more free again: with {} keys and objects of 253,888 bytes on a volume of 1 \
         GiB it may hold {} units retired, where the plan of {} puts may hold {}, and its low-unit mark is {} \
         units, {} bytes.",
        wider.puts,
        grouped(98_240),
        grouped(retired(&wide)),
        shaped.puts,
        grouped(retired(&raised)),
        grouped(low(&wide)),
        grouped(low(&wide) * IO_UNIT as u64)
    ));

    let listing = |config: &Config, clients: u8| Config {
        clients: (2..2 + clients).map(client).collect(),
        ..config.clone()
    };
    let most_clients = |config: &Config, kind: Option<DeviceKind>| {
        let entry = kind.map(crate::host::recover_reach_tests::mapped);
        let plans = |clients: &u8| {
            Plan::of(&listing(config, *clients), CpuSet::empty(), entry.as_ref()).ok()
        };
        let admitted = (1..=64).take_while(|clients| plans(clients).is_some());
        let admitted = admitted.count() as u8;
        (admitted, plans(&admitted).expect("the most clients plan"))
    };
    let stating = |operations| Config {
        volume_iops: Some(operations),
        volume_bytes_per_sec: Some(operations * 262_144),
        ..unstated.clone()
    };
    for (name, config, kind) in [
        ("`ebs` with no stated rate", unstated.clone(), None),
        ("`ebs` at 16,000 operations a second", stating(16_000), None),
        ("`ebs` at 64,000 operations a second", stating(64_000), None),
        (
            "`ebs` at 64,000 operations a second, from 98,304 slots on",
            Config {
                keys_max: 98_240,
                ..stating(64_000)
            },
            None,
        ),
        ("`nvme`", unstated.clone(), Some(DeviceKind::Nvme)),
        ("`hdd`", unstated.clone(), Some(DeviceKind::Hdd)),
    ] {
        let (clients, plan) = most_clients(&config, kind);
        let shaped = plan.shaped();
        page.states(&format!(
            "| {name} | {} | {} | {clients} |",
            shaped.gets, shaped.puts
        ));
    }
    for (name, config, kind) in [
        (
            "On `ebs` at 16,000 operations a second",
            stating(16_000),
            None,
        ),
        ("On `nvme`", unstated.clone(), Some(DeviceKind::Nvme)),
    ] {
        let entry = kind.map(crate::host::recover_reach_tests::mapped);
        let of = |clients| {
            let plan = Plan::of(&listing(&config, clients), CpuSet::empty(), entry.as_ref());
            let shaped = plan.expect("the clients plan").shaped();
            (shaped.gets, shaped.puts)
        };
        let held = of(1);
        assert_eq!(of(held.1 as u8), held);
        assert_eq!(of(held.1 as u8 + 1), (held.0 - 1, held.1 + 1));
        page.states(&format!(
            "{name} an owner of up to {} clients holds {} gets and {} puts.",
            held.1, held.0, held.1
        ));
    }
    let five = Plan::of(&listing(&stating(64_000), 5), CpuSet::empty(), None);
    let five = five.expect("five clients plan at the stated rate");
    let sizes = [8_076_u64, 8_192, 15_743, 241_059];
    let long = sizes.iter().filter(|size| **size > u64::from(FRAGMENT_LEN));
    let of_each = 4_194_304_000 * 9 / 10 / sizes.iter().sum::<u64>();
    let resting = (of_each * long.count() as u64 * GAP_WAIT_US).div_ceil(1_000_000);
    page.states(&format!(
        "keeps it, for up to {GAP_WAIT_US} microseconds where its client is not held up. Hits of {}, {}, {} and {} \
         bytes in equal shares, at nine tenths of 4,194,304,000 bytes a second, hold {resting} of {} places so at the \
         most: a figure worked out and not measured.",
        grouped(sizes[0]),
        grouped(sizes[1]),
        grouped(sizes[2]),
        grouped(sizes[3]),
        five.shaped().gets
    ));
    let (each, all) = (five.owner, five.shaped());
    let own = each.peer_requests - each.peer_put_reserve;
    assert_eq!(all.gets, 5 * own + each.common_gets);
    page.states(&format!(
        "At 64,000 operations each of five clients holds {own} gets of its own and {} are common, so one client \
         reaches {}. Of two busy clients the one that asks first takes the common gets, and the slower one keeps \
         its own {own} at the least. Clients that each stay at an even share, {} of {} gets, are refused none.",
        each.common_gets,
        own + each.common_gets,
        all.gets / 5,
        all.gets
    ));
    page.states(&format!(
        "each of the five holds {}, and {} belong to no client.",
        each.put.peer_puts,
        all.puts - 5 * each.put.peer_puts
    ));
    let lone = Plan::of(&listing(&stating(64_000), 1), CpuSet::empty(), None);
    let lone = lone.expect("one client plans at the stated rate").owner;
    let lone_asked = 32 * u64::from(lone.caps.slots);
    let gets = |owner: &crate::net::OwnerConfig| owner.caps.slots - owner.put.peer_puts;
    let asked = 32 * u64::from(each.caps.slots);
    for session in [
        format!(
            "each of two clients gets {} slots, {} of them for gets, and each of five clients gets {}, {} of \
             them for gets, of which {own} are its own",
            two.caps.slots,
            gets(two),
            each.caps.slots,
            gets(&each)
        ),
        format!(
            "The one client of an owner at that rate gets {0} slots, {1} of them for gets, and reaches them all \
             with `--slots {0}`, which takes {2} receive buffers beside a `--reserve` of {3}: `--pool \
             packet-receive:{4}x16384`, {5} bytes.",
            lone.caps.slots,
            lone.caps.slots - lone.put.peer_puts,
            grouped(lone_asked),
            2_048 + 8,
            lone_asked + 2_056,
            grouped((lone_asked + 2_056) * 16_384)
        ),
        format!(
            "`--slots {}` takes {} receive buffers, {} bytes.",
            each.caps.slots,
            grouped(asked),
            grouped(asked * 16_384)
        ),
    ] {
        assert!(
            flat(&client_page).contains(&session),
            "the client host page states: {session}"
        );
    }
    let crowd = |clients| listing(&unstated, clients);
    let (admitted, fullest) = most_clients(&unstated, None);
    let past = Plan::of(&crowd(admitted + 1), CpuSet::empty(), None).unwrap_err();
    assert_eq!(past.keys, ["client"]);
    assert!(
        Sizing::of(GIB, 1024, 253_888, ENGINE_BYTES, None).is_ok(),
        "the three values plan"
    );
    let pair = Plan::of(&crowd(2), CpuSet::empty(), None).expect("two clients plan");
    let gets = |plan: &Plan| plan.owner.peer_requests - plan.owner.peer_put_reserve;
    page.states(&format!(
        "The owner file's loader takes {CLIENTS_MAX} `client.<n>` lines"
    ));
    let refusal = past.to_string();
    assert!(
        page.raw.lines().any(|line| line == refusal),
        "the page quotes on one line: {refusal}"
    );
    page.states(&format!(
        "and no more than {admitted} hosts read a whole zone that way"
    ));
    page.states(&format!(
        "A zone of N owners with no stated rate is read by at most {admitted} client processes for each owner"
    ));
    let (owner, put) = (&plan.owner, plan.owner.put);
    assert_eq!(pair.owner.peer_put_reserve, put.peer_puts);
    assert_eq!(admitted, 4);
    page.states(&format!(
        "The session of an owner's one client gets {} request slots, that of each of two clients {} and that of \
         each of four {}.",
        owner.caps.slots, pair.owner.caps.slots, fullest.owner.caps.slots
    ));
    let sessions = |kind, keys| {
        let entry = crate::host::recover_reach_tests::mapped(kind);
        let config = configured(64 * GIB, keys, 1_024, None).expect("the sizing configures");
        [1, 2].map(|clients| {
            let plan = Plan::of(&listing(&config, clients), CpuSet::empty(), Some(&entry));
            plan.expect("the clients plan").owner.caps.slots
        })
    };
    let ([ebs_one, ebs_two], [hdd_one, hdd_two]) = (
        sessions(DeviceKind::Ebs, 581_568),
        sessions(DeviceKind::Hdd, 196_544),
    );
    page.states(&format!(
        "An owner that holds small puts adds a slot for each that one client can hold: from 581,568 keys on a \
         session of one client gets {ebs_one} slots on `ebs` and that of each of two {ebs_two}, and from 196,544 keys \
         on {hdd_one} and {hdd_two} on `hdd`."
    ));
    page.states(&format!(
        "The owner holds a client's gets and its puts on places apart: {} places for the gets of each of two \
         clients beside {} common ones, {} for the gets of an owner's one client, and {} for a client's large puts. The owner holds {} large puts, and at the most \
         keys of a volume of 16 GiB or more 26 small ones beside them, so two clients that each hold {} large ones fill that cap.",
        gets(&pair),
        pair.owner.common_gets,
        gets(&plan),
        put.peer_puts,
        put.puts,
        put.peer_puts
    ));
    assert_eq!(2 * put.peer_puts, put.puts);
    let records = plan.index.fills();
    assert_eq!(records, [put.puts as usize]);
    assert_eq!(crate::net::Status::StoragePressure as u16, 9);
    page.states(&format!(
        "The plan's index holds {} fill records, one for each put of the widest cap, and a BEGIN that \
         found none free would end `Failed` with status 9: in the plan's cases two clients that keep {} \
         fills in flight meet none.",
        records[0], put.puts
    ));
    page.states(&format!(
        "A put whose object finds no free run of units waits for one, at most {} ms, and keeps its place \
         through the wait. The plan gives each put a waiting place, {} on `ebs` with no stated rate",
        put.run_wait_us / 1_000,
        put.run_waiters
    ));
    // The window reads up to `PASS` slots per maintenance turn.
    const PASS: u64 = crate::storage::WINDOW_PASS as u64;
    use crate::storage::{OWED_PART, READ_ROW};
    assert_eq!(put.run_waiters, put.puts);
    let widest = new_volume(4 * GIB, most_keys(4 * GIB, 4096), 4096).expect("the most keys plan");
    let slots = u64::from(widest.layout.entries);
    page.states(&format!(
        "A put that finds no free run for its object waits for one, {} ms at the most, and each of the owner's \
         puts, {} on `ebs`, may wait at once. A client's waiting puts hold places of that client's own share, so they \
         refuse no put of another client. Once the first put that waits has waited {} ms, no put behind it \
         takes a free run until it has its run or ends, so a put behind it can end at its own {} ms; while \
         the owner finds no object to evict for the run, the puts behind it take free runs again. Where the pool's \
         window makes the run, it reads the slots that start in one stretch of the volume, at most {} a turn, \
         whatever the count of the slots: a plan with the most keys has {}. A put that has no run inside its {} ms \
         ends `StoragePressure`.",
        put.run_wait_us / 1_000,
        put.puts,
        put.run_wait_us / 2_000,
        put.run_wait_us / 1_000,
        grouped(PASS),
        grouped(slots),
        put.run_wait_us / 1_000
    ));
    let work = |kind| {
        let mapped = crate::host::recover_reach_tests::mapped(kind);
        let plan = Plan::of(&alone, CpuSet::empty(), Some(&mapped));
        plan.expect("the lab configuration plans on each kind")
            .shaped()
            .maintain
    };
    assert_eq!(
        [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd].map(work),
        [4, 4, 6],
        "a turn's maintenance work on each kind, in multiples of the storage's least"
    );
    page.states(&format!(
        "Maintenance runs once in each turn of the owner, and a turn's call takes at most {} times the \
         storage's least work on `nvme` and on `ebs` and {} times on `hdd`.",
        work(DeviceKind::Nvme),
        work(DeviceKind::Hdd)
    ));
    let by_marks = |kind| {
        let mapped = crate::host::recover_reach_tests::mapped(kind);
        let plan = Plan::of(&alone, CpuSet::empty(), Some(&mapped));
        let plan = plan.expect("the lab configuration plans on each kind");
        (plan.owner.maintain_by_marks, plan.owner.held_uploads)
    };
    assert_eq!(
        [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd].map(by_marks),
        [(false, 0), (true, 4), (false, 0)],
        "whether a call of a volume with room takes the least on each kind, and the uploads beside which a longer \
         body's fragments wait for its write commands"
    );
    let line = crate::net::OwnerConfig::MAINTAIN_LINE;
    page.states(&format!(
        "On `nvme` a call takes that most only under need: while the volume's free slots stand under one \
         part in {line} of their mark or its free units under one part in {line} of theirs, behind a call \
         whose hand ended on marked objects with no victim, or while a put waits for room. A call of a \
         volume with room takes the least, and on `ebs` and on `hdd` every call takes the most."
    ));
    page.states(&format!(
        "That holds until the volume lacks more than one part in {OWED_PART} of its free-slot or its low-unit \
         mark, with the evictions in flight counted as done: the hand then takes the {READ_ROW}th marked object \
         in a row, and each {READ_ROW}th behind it until the volume lacks one part in {OWED_PART} or less."
    ));
    page.states(
        "Tables in pages of 2 MiB shorten it, and by more over tens of millions of objects than under a million. The \
         start's line `bytes in 2 MiB pages:` says whether an owner has them.",
    );
    page.states(
        "on `nvme` one of 1,000,000 objects and one of 1,780,000 make room for 4 puts a turn with none that waits, and \
         on `hdd` one of 1,000,000 makes room for 34 fills in ten turns of 100 microseconds (`host::plan::tests`).",
    );
    page.states(&format!(
        "where a filling of the volume brings {} gets or more",
        grouped(crate::storage::FOLLOWED)
    ));
    page.states("one get in 1,024 finds an object older than the age that the volume keeps");
    let on = |kind| {
        let mapped = crate::host::recover_reach_tests::mapped(kind);
        let plan = Plan::of(&alone, CpuSet::empty(), Some(&mapped));
        let plan = plan.expect("the lab configuration plans on each kind");
        let low = plan
            .storage
            .volume()
            .maintenance
            .map(|marks| marks.low_units);
        let low = low.expect("the plan's watermarks");
        let caps = &plan.owner;
        let windows = (caps.caps.window, caps.put.window, caps.batch);
        ((caps.put.puts, caps.put.peer_puts), windows, low)
    };
    let (ebs, nvme, hdd) = (
        on(DeviceKind::Ebs),
        on(DeviceKind::Nvme),
        on(DeviceKind::Hdd),
    );
    let shared = plan
        .storage
        .volume()
        .maintenance
        .map(|marks| marks.low_units);
    // Each mapped kind adds its reserve to its row's low-unit mark, one part in 16 of the lab volume's payload units.
    let kept = plan.storage.geometry().payload_units() / 16;
    assert_eq!(kept, 16_119);
    let rested = shared.map(|low| low + kept - 1_638);
    assert_eq!((ebs.0, ebs.1, Some(ebs.2)), ((4, 2), (32, 16, 16), rested));
    assert_eq!(
        (nvme.0, nvme.1, nvme.2),
        ((23, 11), (32, 32, 32), 4_349 + kept)
    );
    assert_eq!((hdd.0, hdd.1, hdd.2), ((32, 16), ebs.1, 6_050 + kept));
    page.states(&format!(
        "The counts are those of an owner's first start over a new volume of the kind `ebs` with no stated rate, and \
         `kestrike-inspect plan` prints them. That owner holds {} large puts, and in the rows from 16 GiB on 26 small \
         ones beside them.",
        ebs.0.0
    ));
    let entry = crate::host::recover_reach_tests::mapped(DeviceKind::Nvme);
    let two = Config {
        clients: (2..4).map(client).collect(),
        ..configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap()
    };
    let local = Plan::of(&two, CpuSet::empty(), Some(&entry)).expect("two clients plan on nvme");
    let shaped = local.shaped();
    let shape = shaped.shape;
    page.states(&format!(
        "The plan asks the driver for {} queue pairs and a table of {} commands: {} for reads, {} for writes \
         and {} for the metadata command.",
        local.spdk().queue_pairs,
        shape.table_depth,
        shape.read_commands,
        shaped.write_commands,
        shape.metadata_commands
    ));
    let pairs = [("20", 2), ("30", 3), ("40", 4)].map(|(split, ranges)| {
        let part = crate::bind::NvmeBinding {
            volume: format!("vol-0123456789abcd{split}"),
            capacity: ranges * (2 * GIB + (1 << 29)),
            ..entry.clone()
        };
        let owners = Config {
            owners: ranges as u8,
            ..two.clone()
        };
        let plan = Plan::of_range(&owners, CpuSet::empty(), &part);
        let plan = plan.expect("one range's owner plans");
        assert_eq!(plan.shaped().shape.table_depth, shape.table_depth);
        (plan.spdk().queue_pairs, plan.storage.volume().pages_out)
    });
    assert_eq!(pairs.map(|(pairs, _)| pairs), [local.spdk().queue_pairs; 3]);
    assert_eq!(pairs[1], pairs[2]);
    page.states(&format!(
        "An owner of one range of a drive asks {} pairs as well, at every count of ranges. The drive gives half of its \
         rate to its queues of odd number and half to those of even number, and an owner's two pairs are one of each, \
         so each owner reaches the whole drive. With one pair each, the owners on queues of one parity fell short of \
         the operations asked of them where more owners stood on that parity than on the other; with two pairs each, \
         all did alike.",
        pairs[0].0
    ));
    page.states(&format!(
        "An owner alone on its drive starts each read and each fill over the pair with fewer commands out, so it uses \
         both halves from the first command. An owner of one range does the same, but for a read of at most {1} \
         bytes, which a hit of up to 4,096 bytes asks while the owner keeps the record's last bytes in memory: it goes \
         over the first of the two pairs, and over the other only while {0} commands stand out on the first. The first \
         pairs of a drive's ranges are odd and even by turns, and a read or a fill that finds both pairs alike takes the \
         first, so owners that each have few commands out share both halves of the drive. A busy owner of small objects beside idle ones pays for that, since the other half stands idle until {0} \
         commands are out: in one reading of an owner alone under this rule, its hits of one page came later than over \
         both pairs.",
        crate::storage::AttachShape::second_pair_at(DeviceKind::Nvme),
        grouped(crate::storage::AttachShape::SHORT_BLOCKS * IO_UNIT as u64)
    ));
    assert_eq!(local.storage.volume().pages_out, 3);
    page.states(&format!(
        "The count of three is that of an owner alone on its drive: each of two owners keeps {} out and each of three \
         or four {}, by its own commands alone. An owner whose neighbours rest keeps its count until it starts again.",
        pairs[0].1, pairs[1].1
    ));
    page.states(
        "With its count out and fewer than three, such an owner keeps the newest command open until it holds four pages \
         or 25 us have passed since it opened, and then sends it, so one slow write does not hold the owner's later \
         pages back.",
    );
    let caps = &local.owner;
    page.states(&format!(
        "It holds {} gets and {} puts, {} request slots, gives each of two clients {} slots of its own, {} of \
         them for its puts, and a session {} with the {} common gets.",
        shaped.gets,
        shaped.puts,
        caps.request_slots,
        caps.peer_requests,
        caps.put.peer_puts,
        caps.caps.slots,
        caps.common_gets
    ));
    let served = |time_us: u64| {
        let hits = shaped.gets as u64 * 1_000_000 / time_us;
        grouped(hits / 100 * 100)
    };
    page.states(&format!(
        "While it answers no command, {} hits wait for it. At most as many again wait for a place, each for {} ms, \
         and are refused then (status 7), and each further one is refused at once,",
        shaped.gets,
        crate::net::FetchConfig::DEFAULT_RETRY_US / 1_000
    ));
    page.states(&format!(
        "While it answers each command in a time `t`, the owner serves at most {} hits in each `t`: {} a second at \
         1.7 ms and {} at 2.4.",
        shaped.gets,
        served(1_700),
        served(2_400)
    ));
    let queue = |keys: u64, rates: Option<(u64, u64)>| {
        let (volume_iops, volume_bytes_per_sec) = rates.unzip();
        let config = Config {
            volume_iops,
            volume_bytes_per_sec,
            ..configured(GIB, keys, 1_024, ENGINE_BYTES).unwrap()
        };
        let plan = mapped_plan(&config, DeviceKind::Ebs);
        let blocks = crate::failover::records::delta_blocks(&plan.layout());
        (blocks, plan.suffix.limits.queue_blocks)
    };
    // By hand: four delta blocks a key and three more, and the kind's row asks for 8,192.
    assert_eq!(
        [(2_047, RATES), (2_048, RATES), (2_048, None)].map(|(keys, rates)| queue(keys, rates)),
        [(8_191, 8), (8_195, 32), (8_195, 8)]
    );
    page.states(
        "Its journal keeps 8 blocks in all that are not yet durable, the open one and those of the write under way among \
         them. Where the volume states both of its rates and its delta region holds 8,192 blocks or more, as from 2,048 \
         keys on, it keeps 32.",
    );
    let run = AttachShape::suffix_run_of(DeviceKind::Ebs, true) as usize;
    page.states(&format!(
        "over a delta region of 8,192 blocks or more its queue holds 32 blocks in all, the open one and those of the write \
         under way among them: behind a command of {run} blocks it takes {} more.",
        32 - run
    ));
    page.states(&format!(
        "Once an owner on `nvme` or `ebs` has published a checkpoint and while changes go on, the journal's room asks the \
         next pass when half of the region is left, {} blocks of a region of 262,147, where no pass runs. Another trigger \
         can come first under a steady load as well, and its pass begins with more room or with less: the capture \
         ceiling of {} seconds asks one over more than a quarter of the region, a pass that lets in more than the half \
         can be due earlier, and a roll or a restart asks one when it comes ([How a tenure ends](#how-a-tenure-ends)). A \
         start with no checkpoint owes its first pass at once. On a local drive an owner alone took \
         uploads of 1,000 bytes as fast as it could, each of which evicted one object, over 15.1 million slots: each \
         pass ended while the region had room, and no upload was sent again.",
        grouped(262_147 / 2),
        super::super::CAPTURE_CEILING_NS / 1_000_000_000
    ));
    let laid_full =
        configured(128 * GIB, 15_092_920, 1_000, 16 * GIB).expect("the sizing configures");
    let local_drive = crate::host::recover_reach_tests::mapped(DeviceKind::Nvme);
    let full_drive =
        Plan::of(&laid_full, CpuSet::empty(), Some(&local_drive)).expect("the sizing plans");
    assert_eq!(full_drive.layout().entries / 100_000, 151);
    page.states(&format!(
        "The start of an owner of 15.1 million slots prints {} blocks a second. The plan's rule reckons a pass there \
         at {} MB a second and {} nanoseconds a slot. Passes measured since take less.",
        grouped(full_drive.region_blocks_a_second()),
        AttachShape::pass_share(DeviceKind::Nvme).1 / 1_000_000,
        grouped(AttachShape::pass_slot_ns(DeviceKind::Nvme))
    ));
    page.states(&format!(
        "At most {} writes stand open at the device at once: the {} write slots and the metadata slot.",
        shaped.open_writes, shaped.write_commands
    ));
    let pools = local
        .dataplane()
        .arena
        .validate()
        .expect("the arena of the nvme plan validates");
    let backed = pools.backing_len() as u64;
    assert_eq!(backed % huge, 0);
    let count = |kind| pools.pool(kind).count;
    page.states(&format!(
        "Its arena holds {} read buffers and {} write buffers of {} bytes, {} maintenance buffers and {} \
         receive buffers: {} bytes, {} pages of 2 MiB.",
        count(crate::storage::PoolKind::ReadResponse),
        count(crate::storage::PoolKind::ReceiveWrite),
        grouped(u64::from(shape.buffer_bytes)),
        count(crate::storage::PoolKind::Maintenance),
        grouped(u64::from(count(crate::storage::PoolKind::PacketReceive))),
        grouped(backed),
        backed / huge
    ));
    page.states(&format!(
        "Of those receive buffers {} hold the bytes of puts. A client sends up to {} fragments of a put of two \
         fragments or more ahead of READY, so the {} puts take at most {} buffers with them. They are part of the \
         {} fragments of each put's window, so they add no buffer. The port asks for a receive ring of up to {} \
         datagrams.",
        grouped(u64::from(local.receive() - local.dataplane().reserve)),
        caps.put.ahead_large,
        caps.put.puts,
        caps.put.puts * caps.put.ahead_large,
        caps.put.window,
        grouped(u64::from(crate::native::rx_ring_for(
            local.dataplane().receive,
            u16::MAX
        )))
    ));
    page.states(&format!(
        "On `nvme` the owner takes {} datagrams in a poll and sends as many.",
        caps.batch
    ));
    let processors =
        2 + crate::storage::AttachShape::body_checkers(DeviceKind::Nvme, None, None) as u64;
    let drive = NvmeBinding {
        volume: "vol-0123456789abcd".to_owned(),
        capacity: 5_625_000_000_000,
        ..entry
    };
    let owner_of = |owners: u8, keys: u64, engine_bytes: Option<u64>| {
        let split = Split::new(owners, 0).expect("a count of owners");
        let (_, range) = split.span(drive.capacity).expect("a range of whole GiB");
        let config = Config {
            owners,
            ..configured(range, keys, 1_000, engine_bytes).unwrap()
        };
        Plan::of_owner(&config, CpuSet::empty(), Some(&drive), 0)
    };
    let unstated = [2_u8, 4, 8].map(|owners| {
        let admitted = |keys| owner_of(owners, keys, None).is_ok();
        let keys = largest(admitted, 1024, 1 << 32);
        let plan = owner_of(owners, keys, None).expect("the most keys plan");
        (u64::from(owners), keys, plan.budgets())
    });
    let heap = |owners: u64| crate::bind::PROBE_HEAP + owners * crate::bind::PORT_HEAP;
    let several = unstated.map(|(owners, _, budgets)| {
        [
            owners + 1,
            owners + 1,
            owners * processors + 1,
            owners * (backed / huge),
            owners * (backed / huge) + 1 + heap(owners).div_ceil(huge),
            owners * budgets,
        ]
    });
    for (row, name) in [
        "Network interfaces, the host's own among them",
        "IPv4 addresses, the host's own among them",
        "Processors, one for the thread that holds the drive",
        "Pages of 2 MiB for the arenas",
"Pages of 2 MiB with the page of the thread that holds the drive and the native environment's heap",
"Bytes of the three budgets of all owners, on a drive of 5,625 GB with no `engine_bytes` stated",
    ]
    .into_iter()
    .enumerate()
    {
        let [two, four, eight] = several.map(|figures| grouped(figures[row]));
        page.states(&format!("| {name} | {two} | {four} | {eight} |"));
    }
    page.states(&format!(
        "The native environment's heap takes {} bytes for its probe and {} for each owner's port: {} pages for \
         2 owners, {} for 4 and {} for 8.",
        grouped(crate::bind::PROBE_HEAP),
        grouped(crate::bind::PORT_HEAP),
        heap(2).div_ceil(huge),
        heap(4).div_ceil(huge),
        heap(8).div_ceil(huge)
    ));
    for (size, interfaces, vcpus, drives) in [
        ("2xlarge", 4_u64, 8_u64, 1),
        ("4xlarge", 8, 16, 2),
        ("8xlarge", 8, 32, 4),
        ("12xlarge", 12, 48, 2),
        ("16xlarge", 15, 64, 8),
        ("24xlarge", 15, 96, 4),
        ("48xlarge", 24, 192, 8),
    ] {
        let owners = (interfaces - 1).min((vcpus - 1) / processors);
        assert!(
            owners >= drives,
            "one owner on each local drive of an i9g.{size}"
        );
        page.states(&format!(
            "| i9g.{size} | {interfaces} | {vcpus} | {drives} | {owners} |"
        ));
    }
    page.states(&format!(
        "The column counts no drive: one drive takes {} owners at most, so a host of a larger count divides them among \
         its drives.",
        Split::MOST
    ));
    let divided =
        |interfaces: u64, drives: u64| ((interfaces - 1) / drives, (interfaces - 1) % drives);
    let ((of_four, two_left), (of_eight, seven_left)) = (divided(15, 4), divided(24, 8));
    page.states(&format!(
        "Where every drive of a host is divided the interfaces end the count: the 4 drives of an i9g.24xlarge take \
         {of_four} owners each and leave {two_left} interfaces, and the 8 of an i9g.48xlarge take {of_eight} each \
         and leave {seven_left}."
    ));
    let filled = |(owners, keys, _): (u64, u64, u64)| 100 * owners * keys * unit < drive.capacity;
    assert!(unstated.into_iter().all(filled), "{unstated:?}");
    page.states(&format!(
        "With no `engine_bytes` stated 2, 4 and 8 owners of a drive of 5,625 GB hold at most {}, {} and {} keys each, \
         and that many objects of 1,000 bytes fill under 1 in 100 of the drive.",
        grouped(unstated[0].1),
        grouped(unstated[1].1),
        grouped(unstated[2].1)
    ));
    let rolled = super::super::ROLL_US * 1_000 / paced * unit_entries;
    let captured = ceiling_ns / paced * unit_entries;
    let filled_to = |owners: u8, share: u64| {
        let (_, range) = Split::new(owners, 0).unwrap().span(drive.capacity).unwrap();
        let objects = (range / unit * share).div_ceil(100);
        let rests = |plan: &Plan| rest(&plan.storage).expect("the plan's watermarks");
        let wide = |keys| owner_of(owners, keys, Some(1 << 40)).expect("a wide budget plans");
        let keys = largest(|keys| rests(&wide(keys)) < objects, objects, 2 * objects) + 1;
        // By hand: a table of this size has 64 slots and 7,016 for removals above its keys. It keeps free 4,096 and the
        // 15,084 that the kind's rate retires in 172 ms.
        assert_eq!(keys, objects + 4_096 + 15_084 - 64 - 7_016);
        let wide = wide(keys);
        assert_eq!(
            wide.storage.largest_geometry().units(0),
            1,
            "an object a unit"
        );
        let entries = u64::from(wide.layout().entries);
        assert!(entries > rolled && (share == 10 || entries > captured));
        let short = |engine_bytes| {
            let plan = owner_of(owners, keys, Some(engine_bytes));
            plan.map_or(true, |plan| plan.layout() != wide.layout())
        };
        let least = largest(short, 1 << 28, 1 << 40) + 1;
        let plan = owner_of(owners, keys, Some(least)).expect("the least engine budget plans");
        assert_eq!(rests(&plan), objects, "{owners} owners, {share} in 100");
        let stated = owner_of(owners, keys, Some(least + room_bytes)).expect("the file's budget");
        assert!(stated.budgets() >= plan.budgets() + room_bytes);
        (keys, least, plan.budgets())
    };
    for share in [10, 50] {
        let (keys, least, budgets) = filled_to(8, share);
        page.states(&format!(
            "| {share} in 100 | {} | {} | {} | {} | {} |",
            grouped(keys),
            grouped(least),
            grouped(budgets),
            grouped(8 * budgets),
            grouped(2 * filled_to(2, share).2)
        ));
    }
    page.states(&format!(
        "The shares are of the 8 ranges, or of the 2, and not of the drive as it is sold: a range is a whole count of GiB, \
         so the ranges leave a part of the drive. The budgets are those at the least engine budget. The file below states \
         {} bytes more for each owner, and each owner's three budgets are larger by that at the least:",
        grouped(room_bytes)
    ));
    let (least_host, asked) = (64 * GIB, filled_to(8, 50).2);
    assert!(asked > least_host, "the sentence on the smallest host");
    page.states(&format!(
        "An owner of the second row fits no i9g.2xlarge, alone on it or not: its three budgets are {} bytes, and that \
         type has 65,536 MiB, {} bytes, of which its kernel and the hugepages of the owner's arena take their part \
         first",
        grouped(asked),
        grouped(least_host)
    ));
    page.states("asked about 65,543 MB for it. Give an owner of so many keys an i9g.4xlarge, of 131,072 MiB, or fewer keys.");
    let (_, eighth) = Split::new(8, 0).unwrap().span(drive.capacity).unwrap();
    assert!(8 * eighth < drive.capacity && eighth % GIB == 0);
    page.states(&format!(
        "A file for the 8 owners states `owners` as 8, `volume_bytes` as {}, `object_bytes` as 1,000, the row's \
         `keys_max`, the least at which the owner's start rests one object on each {} bytes of the share, and an \
         `engine_bytes` {} bytes above the row's",
        grouped(eighth),
        grouped(unit),
        grouped(room_bytes)
    ));
    page.states(&format!(
        "That is {} keys above the objects, for the slots that the plan keeps free.",
        grouped(4_096 + 15_084 - 64 - 7_016)
    ));
    page.states(&format!(
        "In both rows an owner of the 8 holds more entries than the {} whose paced writes fit the roll cap, and in the \
         second more than the {} of the capture ceiling",
        grouped(rolled),
        grouped(captured)
    ));
    let bytes = shaped
        .get_bytes
        .expect("the row of nvme counts its GETs by bytes");
    page.states(&format!(
        "A get reads once its record's bytes fit under the {} bytes of records that the drive reads for the \
         owner at once, and while fewer than {} gets hold a read.",
        grouped(bytes),
        shaped.gets
    ));
    page.states(&format!(
        "A get gives its bytes back when the drive has delivered its record. It keeps its place and its read \
         buffers until its client's receipt, up to {GAP_WAIT_US} microseconds behind the last fragment where its \
         client is not held up.",
    ));
    let shared = [2, 3, 5].map(|owners| {
        let grant = crate::storage::HostGrant {
            owners,
            ..local.grant()
        };
        let driver = crate::storage::DriverGrant::expected(DeviceKind::Nvme, None);
        let shaped =
            crate::storage::AttachShape::derive(Some(DeviceKind::Nvme), &driver, 8192, &grant);
        let shaped = shaped.expect("the grant of the plan with more owners");
        grouped(shaped.get_bytes.expect("the row's bytes over the owners"))
    });
    page.states(&format!(
        "The kind's row holds the {} bytes for the drive, and the rule divides them among the owners that \
         share the drive: {} for each of two, {} for each of three and {} for each of five.",
        grouped(bytes),
        shared[0],
        shared[1],
        shared[2]
    ));
    page.states(
        "One drive of this kind, shared by three owners, read nearer to its own rate at 4,096 bytes under this rule \
         than with 72 gets an owner.",
    );
    page.states(
        "A get that fits no more keeps its request slot and waits with its deadline running, a get of at \
         most 16,384 bytes of record in one list and a larger one in another, each list in order of \
         arrival.",
    );
    let pair = crate::storage::AttachShape::facts(DeviceKind::Nvme).queue;
    page.states(&format!(
        "The table's {} commands beyond the {pair} of one queue pair are read commands, so the {} writes \
         and the {} puts are those of a table of {pair}.",
        u32::from(shape.table_depth) - pair,
        shaped.write_commands,
        shaped.puts
    ));
    let buffered = crate::net::BUFFERS_PER_READ + u32::from(shape.read_ahead);
    let read_buffers = count(crate::storage::PoolKind::ReadResponse);
    assert_eq!(
        (EXTENT_PAYLOAD + 512).div_ceil(u64::from(shape.buffer_bytes)),
        2,
        "the largest object and its header in read commands"
    );
    let longer = read_buffers - shaped.gets;
    page.states(&format!(
        "A get of one read command keeps one read buffer and a get of more keeps up to {buffered}. The largest \
         object is read in two commands, and the {read_buffers} buffers hold {} gets of which {longer} read two.",
        shaped.gets
    ));
    let before = (32_u32 << 20) / shape.buffer_bytes;
    let added = u64::from(read_buffers - before) * u64::from(shape.buffer_bytes);
    page.states(&format!(
        "The {} read buffers above the {before} of the earlier plan add {} bytes to an owner's arena, \
         and {} to those of three owners of one drive.",
        read_buffers - before,
        grouped(added),
        grouped(3 * added)
    ));
    page.states(&format!(
        "Each of the {} puts has a waiting place for a free run of units, as each of the {} puts has on \
         `ebs`.",
        caps.put.run_waiters, put.run_waiters
    ));
    page.states(&format!(
        "Its low-unit mark is {} units where the mark of an owner of {} puts is {}",
        grouped(nvme.2),
        ebs.0.0,
        grouped(ebs.2)
    ));
    let share = crate::storage::Rest::SHARE;
    assert_eq!(share, 16);
    page.states(&format!(
        "Each holds the {} units that a mapped kind keeps over a volume of this size for removals that wait \
         for their certified end, one part in {share} of the payload.",
        grouped(kept)
    ));
    let rates = [DeviceKind::Nvme, DeviceKind::Ebs, DeviceKind::Hdd]
        .map(|kind| AttachShape::rest_over(kind, kept_ms, u64::MAX, usize::MAX));
    let slots = rates.map(|rest| grouped(rest.slots as u64 * share));
    let units = rates.map(|rest| grouped(rest.units * share));
    page.states(&format!(
        "That part is the whole reserve of a table under {} slots on `nvme`, {} on `ebs` and {} on `hdd`, and \
         of a payload under {}, {} and {} units.",
        slots[0], slots[1], slots[2], units[0], units[1], units[2]
    ));
    page.states(&format!(
        "A larger volume keeps what its kind's rate retires in 172 ms: {}, {} and {} slots and {}, {} and {} \
         units.",
        grouped(rates[0].slots as u64),
        grouped(rates[1].slots as u64),
        grouped(rates[2].slots as u64),
        grouped(rates[0].units),
        grouped(rates[1].units),
        grouped(rates[2].units)
    ));
    let told = AttachShape::rest(DeviceKind::Nvme, u64::MAX, usize::MAX);
    let (slots, units) = (rates[0].slots - told.slots, rates[0].units - told.units);
    assert_eq!((40 + 3 * 44, (units * 4_096) >> 20), (kept_ms, 526));
    page.states(&format!(
        "An owner asks for the step at 40 ms of removals, and three calls can pass before it ends, so {kept_ms} ms \
         carry a store that answers a call in up to 44 ms at the kind's rate. An owner on `nvme` keeps {} slots \
         and {} units more for it than for the 80 ms it is told, 526 MiB of a drive.",
        grouped(slots as u64),
        grouped(units)
    ));
    let both = two.clients.len() as u64 * caps.put.peer_puts as u64;
    let written = [20, 50, 200].map(|write_ms| both * 1_000 / write_ms);
    page.states(&format!(
        "in one write time a client publishes at most its {} puts, and two clients together {both} of the owner's {}. \
         The ceiling of an owner with two clients is so {} a second at 20 ms a write, {} at 50 ms and {} at 200 ms.",
        caps.put.peer_puts,
        caps.put.puts,
        grouped(written[0]),
        written[1],
        written[2]
    ));
    let waited_ms = caps.put.run_wait_us / 1_000;
    page.states(&format!(
        "its PUTs stand together, each up to {waited_ms} ms, and then end failed with none of their bytes \
         sent but those ahead of READY."
    ));
    let carried_ms = (((kept_ms - 40) * 10).div_ceil(9) + waited_ms).div_ceil(3);
    page.states(&format!(
        "At nine tenths of the kind's rate that wait carries a store of up to {carried_ms} ms a call, and beside a \
         slower one a full owner refuses fills."
    ));
    page.states(&format!(
        "The recovery line's `slow-store-calls` counts calls above {} ms alone, so it says nothing of such a store.",
        crate::storage::store::SLOW_CALL_US / 1_000
    ));
    page.states(
        "What an `ebs` volume keeps whose file states its bytes stands in one place, \
         [Under a stated rate](#under-a-stated-rate).",
    );
    let (room, mib) = (
        rates[0].units,
        (rates[0].units * unit * 10 / (1 << 20) + 5) / 10,
    );
    let hundredths = |config: Config| {
        let payload = mapped_plan(&config, DeviceKind::Nvme)
            .storage
            .geometry()
            .payload_units();
        (room * 20_000 / payload).div_ceil(2)
    };
    let sizes = [64 * GIB, 400_000_000_000 / unit * unit];
    let parts =
        sizes.map(|volume| hundredths(configured(volume, 1_000_000, 1_000, ENGINE_BYTES).unwrap()));
    page.states(&format!(
        "On `nvme` that room is a sixteenth of a payload under {:.2} GiB and {mib} MiB of a larger one: {}.{:02} in \
         100 of a volume of 64 GiB and {}.{:02} of one of 400 GB.",
        (room * share * unit) as f64 / GIB as f64,
        parts[0] / 100,
        parts[0] % 100,
        parts[1] / 100,
        parts[1] % 100
    ));
    let full = sizes.map(|volume| {
        hundredths(configured(volume, volume / 262_144, 253_888, ENGINE_BYTES).unwrap())
    });
    page.states(&format!(
        "loses the most where those keys just fill the volume: {}.{:02} in 100 of its hits at 64 GiB and {}.{:02} at \
         400 GB, by the same count. It loses none where they take 98 in 100 of the volume or less.",
        full[0] / 100,
        full[0] % 100,
        full[1] / 100,
        full[1] % 100
    ));
    let fills = |kind| {
        let mapped = crate::host::recover_reach_tests::mapped(kind);
        let sizing = Sizing::on_kind(24 * GIB, 956_874, 1_000, ENGINE_BYTES, None, Some(&mapped));
        sizing.expect("the sizing plans").fills
    };
    // One in 16 of 956,938 slots, 59,808, on `nvme`; the mark alone on the others: 934 and 10,058 slots on `ebs`, 3,738
    // and 7,016 on `hdd`.
    assert_eq!(
        [DeviceKind::Nvme, DeviceKind::Ebs, DeviceKind::Hdd].map(fills),
        [59_808, 10_992, 10_754].map(|slots| slots * 1_000 / 132)
    );
    let second = AttachShape::rest_over(DeviceKind::Nvme, 1_000, u64::MAX, usize::MAX);
    page.states(&format!(
        "The mark counts the kind's rate in objects of {} bytes, {} a second.",
        grouped(crate::storage::Rest::OBJECT_BYTES),
        grouped(second.slots as u64)
    ));
    page.states(
        "maintenance keeps free the slots that they take in 132 ms, three calls of a store of 44 ms, where those are \
         more than the mark. It keeps at most one slot in 16. At 250,000 fills a second those are 33,000 slots, and a \
         table under 528,000 slots meets the one in 16 first.",
    );
    page.states(&format!(
        "`fills_a_second`: {} for an `nvme` owner of 956,874 keys on 24 GiB.",
        grouped(fills(DeviceKind::Nvme))
    ));
    page.states(
        "it has the mark's own slots alone: 18,822 on that table, 75 ms at 250,000 fills a second.",
    );
    let begun = configured(24 * GIB, 956_874, 1_000, ENGINE_BYTES).unwrap();
    let begun = mapped_plan(&begun, DeviceKind::Nvme).storage;
    let mark = begun
        .volume()
        .maintenance
        .expect("watermarks")
        .min_free_slots as u64;
    let rests = rest(&begun).expect("the plan's watermarks");
    let fewer = 250_000 * 132 / 1_000 - mark;
    let tenths = (fewer * 1_000 + rests / 2) / rests;
    page.states(&format!(
        "At 956,874 keys on 24 GiB with objects of 1,000 bytes a start begins with a mark of {} slots and rests {} \
         objects. At 250,000 fills a second it keeps 33,000 slots free and rests {} fewer, {}.{} in 100",
        grouped(mark),
        grouped(rests),
        grouped(fewer),
        tenths / 10,
        tenths % 10
    ));
    page.states(
        "Beside a store of 40 ms a call a full simulated owner of 956,874 keys takes 250,000 fills of 1,000 bytes a \
         second and refuses none \
         (`host::plan::tests::limit::a_full_drive_at_250_000_small_puts_a_second_beside_a_store_of_40_milliseconds_refuses_none`).",
    );
    let start_rests = |kind| {
        let config = configured(16 * GIB, 1_831_821, 1_000, ENGINE_BYTES).unwrap();
        rest(&mapped_plan(&config, kind).storage).expect("the plan's watermarks")
    };
    let starts = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd].map(start_rests);
    page.states(&format!(
        "At 1,831,821 keys on 16 GiB with objects of 1,000 bytes {} rest on `ebs` with no stated rate, {} on \
         `nvme` and {} on `hdd`.",
        grouped(starts[0]),
        grouped(starts[1]),
        grouped(starts[2])
    ));
    let small = Config {
        volume_iops: Some(64_000),
        volume_bytes_per_sec: Some(4_194_304_000),
        ..configured(43_532_288, 1_024, 253_888, None).unwrap()
    };
    let rests =
        [mapped_plan(&small, DeviceKind::Ebs), planned(&small)].map(|plan| rest(&plan.storage));
    assert_eq!(rests, [Some(5), Some(2)]);
    page.states(
        "Where it does not fit, the start goes without one and can rest more: 5 objects of 253,888 bytes beside 2, at \
         1,024 keys on 43,532,288 bytes with 64,000 operations and 4,194,304,000 bytes a second stated.",
    );
    let threads = AttachShape::body_checkers(DeviceKind::Nvme, None, None);
    let zone = |owners: u64, volume: u64, keys: u64, engine: Option<u64>| {
        let config = configured(volume, keys, 1_000, engine).expect("the sizing configures");
        let plan = mapped_plan(&config, DeviceKind::Nvme);
        let rests = owners * rest(&plan.storage).expect("the plan's watermarks");
        assert!(rests >= 200_000_000, "{owners} owners rest {rests}");
        let bytes = owners * plan.budgets();
        (
            owners * (2 + threads as u64),
            (bytes + 500_000_000) / 1_000_000_000,
            u64::from(plan.layout().entries),
        )
    };
    let engine = 1_557_237_088;
    let small = zone(111, 16 * GIB, 1_831_821, None);
    let large = zone(21, 64 * GIB, 10_004_096, Some(engine));
    page.states(&format!(
        "200,000,000 objects of 1,000 bytes take 111 owners of 1,831,821 keys on 111 drives, with {} CPUs and {} GB \
         of memory for their starts, or 21 owners of 10,004,096 keys on 21 drives, with {} CPUs and {} GB. The first \
         owner lays out a volume of 16 GiB, and the second one of 64 GiB under an `engine_bytes` of {}. No device \
         has run an owner of 10,004,096 keys.",
        small.0,
        small.1,
        large.0,
        large.1,
        grouped(engine)
    ));
    page.states(&format!(
        "A restart request that ran a pass of its own ended `resumed-deadline` there: its {} entries stand above the \
         count that [A larger owner](#a-larger-owner) gives for such a request.",
        grouped(large.2)
    ));
    let (operations, bytes) = (64_000_u64, 4_194_304_000_u64);
    page.states(&format!(
        "{} are {} PUTs of 253,888 bytes",
        grouped(bytes),
        grouped(bytes / (63 * unit))
    ));
    page.states(&format!("{} on that volume", grouped(operations)));
    let uncertified = AttachShape::suffix_uncertified(DeviceKind::Ebs);
    let blocks_a_second = 2_400_u64;
    page.states(&format!(
        "{} blocks above the end that the store last recorded: 0.{} s at {} blocks a second",
        grouped(uncertified),
        uncertified * 100 / blocks_a_second,
        grouped(blocks_a_second)
    ));
    page.states(&format!(
        "The plan keeps free slots for up to {} PUTs of 4,096 bytes a second, which is no measured limit of \
         this volume. The plan asks a second thread",
        grouped(crate::storage::Rest::OWNER_REMOVES)
    ));
    let ahead = uncertified / 2;
    page.states(&format!(
        "At {} blocks a second an owner fills it in 0.{} s, and it asks its next step {} blocks ahead, 0.{} s.",
        grouped(blocks_a_second),
        uncertified * 100 / blocks_a_second,
        grouped(ahead),
        (ahead * 100 + blocks_a_second / 2) / blocks_a_second
    ));
    page.states(
        "In the simulated cases of `host::plan::tests::pace` the journal took the records of each fill through a step of \
         4 s from 900 blocks a second to 3,960 over 1,532,000 objects, and to 6,000 over 968,000. The objects are a \
         count that the case gives the pass, which walks the slots faster than the plan does.",
    );
    let lowered = |queue: u32| {
        let driver = crate::storage::DriverGrant {
            queue,
            transfer: shape.buffer_bytes,
            report: None,
        };
        crate::storage::AttachShape::derive(Some(DeviceKind::Nvme), &driver, 8192, &local.grant())
    };
    let (half, least) = (
        lowered(48).expect("a driver of 48 commands"),
        lowered(24).expect("a driver of 24 commands"),
    );
    for kept in [&half, &least] {
        assert_eq!(
            (kept.read_buffers, kept.write_buffers),
            (shaped.read_buffers, shaped.write_buffers),
            "the same arena"
        );
    }
    page.states(&format!(
        "Where the driver keeps {} commands, the same owner attaches once and serves over the same arena \
         with a table of {}: {} reads and {} writes, {} gets and {} puts. Where it keeps {}, the table is \
         {}: {} reads and {} writes, {} gets and {} puts.",
        half.shape.table_depth,
        half.shape.table_depth,
        half.shape.read_commands,
        half.write_commands,
        half.gets,
        half.puts,
        least.shape.table_depth,
        least.shape.table_depth,
        least.shape.read_commands,
        least.write_commands,
        least.gets,
        least.puts
    ));
    assert!(
        lowered(23).is_err(),
        "a driver under the 24 commands of the kind's least shape"
    );
    let entry = crate::host::recover_reach_tests::mapped(DeviceKind::Hdd);
    let rotating = Plan::of(&two, CpuSet::empty(), Some(&entry)).expect("two clients plan on hdd");
    let shaped = rotating.shaped();
    let shape = shaped.shape;
    page.states(&format!(
        "The plan asks the driver for a table of {} commands: {} for reads, {} for writes and {} for the \
         metadata command. Its writes join in commands of up to {} bytes.",
        shape.table_depth,
        shape.read_commands,
        shaped.write_commands,
        shape.metadata_commands,
        grouped(u64::from(shape.write_join))
    ));
    let caps = &rotating.owner;
    page.states(&format!(
        "It holds {} gets and {} puts, {} request slots, gives each of two clients {} slots of its own, {} of \
         them for its puts, and a session {} with the {} common gets.",
        shaped.gets,
        shaped.puts,
        caps.request_slots,
        caps.peer_requests,
        caps.put.peer_puts,
        caps.caps.slots,
        caps.common_gets
    ));
    page.states(&format!(
        "At most {} writes stand open at the device at once, under the {} write slots and the metadata \
         slot.",
        shaped.open_writes, shaped.write_commands
    ));
    let pools =
        (rotating.dataplane().arena.validate()).expect("the arena of the hdd plan validates");
    let backed = pools.backing_len() as u64;
    assert_eq!(backed % huge, 0);
    let count = |kind| pools.pool(kind).count;
    page.states(&format!(
        "Its arena holds {} read buffers and {} write buffers of {} bytes, {} maintenance buffers and {} \
         receive buffers: {} bytes, {} pages of 2 MiB.",
        count(crate::storage::PoolKind::ReadResponse),
        count(crate::storage::PoolKind::ReceiveWrite),
        grouped(u64::from(shape.buffer_bytes)),
        count(crate::storage::PoolKind::Maintenance),
        grouped(u64::from(count(crate::storage::PoolKind::PacketReceive))),
        grouped(backed),
        backed / huge
    ));
    let maintenance = pools.pool(crate::storage::PoolKind::Maintenance);
    let grown =
        u64::from(maintenance.count) * u64::from(maintenance.buffer_len - shape.buffer_bytes);
    assert_eq!(grown % huge, 0);
    page.states(&format!(
        "Each maintenance buffer holds {} bytes, the {} blocks of one journal command, where it held {}: the \
         arena of an owner on `hdd` grows by {} bytes, {} pages of 2 MiB.",
        grouped(u64::from(maintenance.buffer_len)),
        crate::storage::AttachShape::suffix_run(DeviceKind::Hdd),
        grouped(u64::from(shape.buffer_bytes)),
        grouped(grown),
        grown / huge
    ));
    let charged = |kind| super::super::tests::cold_start_charge(&alone, kind);
    page.states(&format!(
        "With one client, 1,024 keys and an `object_bytes` of 253,888 on a volume of 1 GiB, an owner on \
         `hdd` charges {} bytes inside its start's allowance for the arena, a cold attach, the endpoint, \
         the native stages and the capture's side list, where one on `ebs` charges {}; the charge grows \
         with `keys_max`.",
        grouped(charged(Some(DeviceKind::Hdd)) as u64),
        grouped(charged(None) as u64)
    ));
    page.states(&format!(
        "Each of the {} puts on `hdd` has a waiting place for a free run of units and a fill record.",
        caps.put.run_waiters
    ));
    assert_eq!(rotating.index.fills(), [caps.put.puts as usize]);
    let keyed = |keys_max: u64| {
        let config = Config {
            keys_max,
            ..two.clone()
        };
        Plan::of(&config, CpuSet::empty(), Some(&entry)).expect("the key count plans on hdd")
    };
    let most = AttachShape::facts(DeviceKind::Hdd).puts_all.unwrap() - shaped.puts;
    let none = largest(|keys| keyed(keys).shaped().small_puts == 0, 1024, 1 << 20);
    let fewer = largest(|keys| keyed(keys).shaped().small_puts < most, 1024, 1 << 20);
    let full = keyed(fewer + 1);
    let marks = full.storage.volume().maintenance.expect("watermarks");
    let pools = full
        .dataplane()
        .arena
        .validate()
        .expect("the arena validates");
    page.states(&format!(
        "From {} keys on an owner on `hdd` also holds small puts, each of a record of at most {} bytes: one \
         for each two object slots that its maintenance keeps free past {}, and {} of them from {} keys on, \
         {} for each of two clients. Its arena then holds a small buffer of {} bytes for each small put and \
         {} receive buffers in all and takes {} bytes, {} pages of 2 MiB, and its low-unit mark is {} units.",
        grouped(none + 1),
        grouped(u64::from(crate::storage::SMALL_EXTENT)),
        super::super::SPARE,
        full.shaped().small_puts,
        grouped(fewer + 1),
        full.owner.put.peer_small_puts,
        grouped(u64::from(
            pools.pool(crate::storage::PoolKind::ReceiveSmall).buffer_len
        )),
        grouped(u64::from(
            pools.pool(crate::storage::PoolKind::PacketReceive).count
        )),
        grouped(pools.backing_len() as u64),
        pools.backing_len() as u64 / huge,
        grouped(marks.low_units)
    ));
    let shared = |keys_max: u64, volume_iops: Option<u64>| {
        let config = Config {
            keys_max,
            volume_iops,
            ..two.clone()
        };
        Plan::of(&config, CpuSet::empty(), None).expect("the key count plans on ebs")
    };
    let few = shared(1024, None).shaped();
    let most = AttachShape::facts(DeviceKind::Ebs).puts_all.unwrap() - few.puts;
    let fewer = largest(
        |keys| shared(keys, None).shaped().small_puts < most,
        1024,
        1 << 20,
    );
    let full = shared(fewer + 1, None);
    let pools = full
        .dataplane()
        .arena
        .validate()
        .expect("the arena validates");
    page.states(&format!(
        "An owner on `ebs` holds small puts by the same rule beside its {}: {} of them from {} keys on, where \
         its arena holds {} receive buffers and takes {} bytes, {} pages of 2 MiB.",
        few.puts,
        full.shaped().small_puts,
        grouped(fewer + 1),
        grouped(u64::from(
            pools.pool(crate::storage::PoolKind::PacketReceive).count
        )),
        grouped(pools.backing_len() as u64),
        pools.backing_len() as u64 / huge
    ));
    let left = |volume: u64| {
        let most = configured(volume, most_keys(volume, 4096), 4096, ENGINE_BYTES);
        new_plan(&most.unwrap()).shaped().small_puts
    };
    assert_eq!(left(16 * GIB), left(1024 * GIB));
    page.states(&format!(
        "A plan holds as many small puts as its engine budget leaves fill records for: {} on `ebs` at the most \
         keys of the table's rows from 16 GiB on. It holds none where they number fewer than its clients, or \
         fewer than two, and the owner then starts without them and prints no refusal.",
        left(16 * GIB)
    ));
    let few_keys = Config {
        keys_max: none + 1,
        ..two.clone()
    };
    let rotating_small = |clients| {
        let plan = Plan::of(&listing(&few_keys, clients), CpuSet::empty(), Some(&entry));
        plan.expect("the clients plan on hdd").shaped().small_puts
    };
    assert_eq!((rotating_small(2), rotating_small(3)), (2, 0));
    page.states(&format!(
        "An owner on `hdd` with {} keys has places for {}, so it holds none from the third client on.",
        grouped(none + 1),
        rotating_small(2)
    ));
    let kept = |config: &Config, kind| most_clients(config, kind).1.shaped().small_puts;
    let classed = |keys_max| Config {
        keys_max,
        ..two.clone()
    };
    page.states(&format!(
        "The {} of an owner on `hdd` and the {} of one on `ebs` stand at every count of clients that those \
         plans admit.",
        kept(&classed(524_224), Some(DeviceKind::Hdd)),
        kept(&classed(fewer + 1), None)
    ));
    let most = configured(16 * GIB, most_keys(16 * GIB, 20_000), 20_000, ENGINE_BYTES).unwrap();
    let bare = Plan::with_free(
        &most,
        CpuSet::empty(),
        None,
        super::super::Form {
            most: super::super::AskedRegion::of(&most, None).region,
            top: false,
        },
        None,
    );
    let bare = rest(&bare.expect("the plan with no small put").storage);
    let fewer = bare.unwrap() - rest(&new_plan(&most).storage).unwrap();
    page.states(&format!(
        "The low-unit mark of a plan with small puts stands higher by their units and their retired \
         allowance, so a volume that such a plan opens again rests a few objects fewer than it held, \
         {fewer} of 20,000 bytes at the most keys on 16 GiB, and its maintenance evicts down to the mark."
    ));
    let plans = |mib: u64, kind| {
        let entry = crate::host::recover_reach_tests::mapped(kind);
        (configured(mib << 20, 1024, 253_888, ENGINE_BYTES).ok())
            .is_some_and(|config| Plan::of(&config, CpuSet::empty(), Some(&entry)).is_ok())
    };
    let smallest = |kind| {
        let least = (1..=4096).find(|mib| plans(*mib, kind));
        least.expect("a volume of 4 GiB plans")
    };
    let (least_hdd, least_ebs) = (smallest(DeviceKind::Hdd), smallest(DeviceKind::Ebs));
    assert!((least_hdd..least_hdd + 64).all(|mib| plans(mib, DeviceKind::Hdd)));
    let large_objects = configured(64 * GIB, 300_000, 253_888, None).unwrap();
    let hdd_rests = rest(&mapped_plan(&large_objects, DeviceKind::Hdd).storage).unwrap();
    let table_rests = new_volume(64 * GIB, 300_000, 253_888).unwrap().rest;
    let alike = configured(GIB, 4_096, 253_888, ENGINE_BYTES).unwrap();
    let [on_hdd, on_ebs] = [DeviceKind::Hdd, DeviceKind::Ebs].map(|kind| {
        let plan = mapped_plan(&alike, kind);
        assert_eq!(plan.shaped().small_puts, 0, "{kind}");
        let sizing = Sizing::planned(&alike, None, plan, false).expect("the sizing plans");
        assert_eq!(sizing.delta_blocks, 16_387, "{kind}");
        sizing.rest
    });
    page.states(&format!(
        "On `hdd` the {} large puts raise the low-unit mark, so fewer large objects rest than on `ebs` also where both \
         lay out as many delta blocks. At 4,096 keys on 1 GiB both lay out 16,387, and {} objects of 253,888 bytes \
         rest on `hdd` and {} on `ebs`, {} fewer. A new `hdd` volume of more keys lays out more of them and rests \
         fewer again: {} fewer at 300,000 keys on 64 GiB. The smallest volume of whole MiB that plans at 1,024 keys \
         and that `object_bytes` is {least_hdd} MiB, where {least_ebs} MiB plan on `ebs`.",
        hdd.0.0,
        grouped(on_hdd),
        grouped(on_ebs),
        on_ebs - on_hdd,
        grouped(table_rests - hdd_rests)
    ));
    let lowered = |queue: u32| {
        let driver = crate::storage::DriverGrant {
            queue,
            transfer: shape.buffer_bytes,
            report: None,
        };
        crate::storage::AttachShape::derive(Some(DeviceKind::Hdd), &driver, 8192, &rotating.grant())
    };
    let (half, least) = (
        lowered(24).expect("a driver of 24 commands"),
        lowered(16).expect("a driver of 16 commands"),
    );
    for kept in [&half, &least] {
        assert_eq!(
            (kept.read_buffers, kept.write_buffers),
            (shaped.read_buffers, shaped.write_buffers),
            "the same arena"
        );
    }
    page.states(&format!(
        "Where the driver of an `hdd` device keeps {} commands at a transfer of 262,144 bytes, the owner \
         serves over the same arena with a table of {}: {} reads and {} writes, {} gets and {} puts. Where \
         it keeps {}, the table is {}: {} reads and {} writes, {} gets and {} puts. A driver that keeps \
         fewer than 16 is refused at the start.",
        half.shape.table_depth,
        half.shape.table_depth,
        half.shape.read_commands,
        half.write_commands,
        half.gets,
        half.puts,
        least.shape.table_depth,
        least.shape.table_depth,
        least.shape.read_commands,
        least.write_commands,
        least.gets,
        least.puts
    ));
    assert!(
        lowered(15).is_err(),
        "a driver under the 16 commands of the kind's least shape"
    );
    page.states(&format!(
        "On a disk of the kind `hdd` that stands on the \
         instance's own controller, whose reads and writes \
         share one queue, the storage holds a fill's write back while a get's read command stands at the \
         device: one held write goes for each {} such commands that end, and every held write goes once {} \
         ms have passed since the first was held. An `hdd` volume of the EBS controller, as an `st1` volume \
         is, holds no write back: a fill's write goes beside a standing read.",
        8,
        grouped(1_000)
    ));
    page.states(&format!(
        "so where reads end at about {} a second the last of {} held puts would wait close to {} ms, past \
         the {} ms at which the owner ends a put, and the last of them end unpublished; at fewer, every \
         held put goes at {} ms.",
        8,
        hdd.0.0,
        grouped(u64::from(hdd.0.0) * 1_000),
        grouped(rotating.owner.serve.max_wait_us / 1_000),
        grouped(1_000)
    ));
    assert!(
        u64::from(hdd.0.0) * 1_000_000 > rotating.owner.serve.max_wait_us,
        "the wait of the last held put passes the owner's cap on a put"
    );
    let fragment = u64::from(crate::net::FRAGMENT_LEN);
    let held = crate::net::FragmentGeometry::fragments(253_888);
    assert_eq!(u64::from(owner.caps.window), held + 1);
    page.states(&format!(
        "A get's window is {} fragments of {} bytes, one more than the {held} of the largest object, so an \
         owner sends a whole object ahead of the client's first receipt.",
        owner.caps.window,
        grouped(fragment)
    ));
    page.states(&format!(
        "A put's window is {} fragments on `nvme`, a whole object too, and {} on `ebs` and `hdd`, {} bytes. \
         Each holds where both ends advertise {}:",
        crate::host::plan::window(crate::storage::AttachShape::grants_whole(DeviceKind::Nvme)),
        put.window,
        grouped(u64::from(put.window) * fragment),
        owner.caps.window
    ));
    let older = crate::net::Caps {
        window: 16,
        ..owner.caps
    };
    assert_eq!(owner.caps.meet(older).window, 16);
    page.states(
        "a session takes the lesser of its two ends' windows, so a client that advertises 16 keeps 16",
    );
    page.states(&format!(
        "The owner takes {} datagrams in a poll and sends as many.",
        owner.batch
    ));
    page.states(&format!(
        "Serve more client processes from one owner than its plan admits, {admitted} on `ebs` with no stated \
         rate, so no more than {admitted} hosts read a whole zone of such owners."
    ));

    let few = sized(GIB, 64, 4096).delta_blocks;
    let (lab, least) = (
        sized(GIB, 1024, 4096).delta_blocks,
        sized(GIB, 256, 4096).delta_blocks,
    );
    assert!(sized(GIB, 255, 4096).delta_blocks < least && least < lab && lab < delta);
    page.states(&format!(
        "blocks, four for each key of `keys_max`: {few} for a sizing of 64 keys, {} for one of 256 keys and \
         {} for one of 4,096 keys or more",
        grouped(least),
        grouped(delta)
    ));
    let bounds_at = |kind: Option<crate::bind::DeviceKind>, keys: u64| {
        let entry = kind.map(crate::host::recover_reach_tests::mapped);
        let config = configured(GIB, keys, 4096, ENGINE_BYTES).unwrap();
        let plan = Plan::of(&config, CpuSet::empty(), entry.as_ref()).expect("the kind plans");
        let plane = Plane(Box::new(fresh_tests::plane()));
        let hosted = crate::host::plan::tests::hosted(&plan, &std::rc::Rc::default());
        plan.serving(plane, config.periods, hosted).bounds
    };
    let bounds = |kind| bounds_at(kind, 1024);
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    assert_eq!(bounds(Some(Hdd)).limits.flush_ns, 1);
    assert_eq!(SUFFIX.limits.flush_ns, 1);
    page.states("On a rotating disk the age is one nanosecond");
    let ebs = bounds(Some(Ebs));
    assert_eq!(bounds(None), ebs);
    let volume = bounds_at(Some(Ebs), 4096);
    assert_eq!(bounds_at(None, 4096), volume);
    assert_eq!(
        (volume.limits.flush_ns, volume.limits.rest_ns),
        (ebs.limits.flush_ns, ebs.limits.rest_ns)
    );
    let gather = u64::from(ebs.limits.flush_ns);
    assert_eq!(gather, 2_000_000);
    page.states(
        "On an EBS volume that age is two milliseconds: the records that arrive within two milliseconds of a \
         block's first record share it",
    );
    let a_second = 1_000_000_000 / gather;
    let seconds = (delta + a_second / 2) / a_second;
    page.states(&format!(
        "writes {a_second} blocks a second at the most, so a region of {} blocks lasts about \
         {seconds} s",
        grouped(delta)
    ));
    let nvme = bounds(Some(Nvme));
    let wait = u64::from(nvme.limits.flush_ns) / 1_000;
    page.states(&format!(
        "On an NVMe device the age is {wait} microseconds: the records that arrive within {wait} microseconds \
         of a block's first record share it"
    ));
    page.states(&format!(
        "as the records within {} milliseconds of a block's first do on an EBS volume",
        gather / 1_000_000
    ));
    let (paced_unit, _) = crate::storage::AttachShape::pass_share(DeviceKind::Nvme);
    let paced_unit = super::super::unit_ns(paced_unit);
    let blocks = delta - margin;
    let laid = |bytes| {
        let config = configured(bytes, 8_000_000, 1_024, 8 * GIB).expect("the sizing configures");
        crate::failover::records::delta_blocks(&mapped_plan(&config, Nvme).layout())
    };
    let (kept, long) = (laid(63 * GIB), laid(64 * GIB));
    let charged = |keys: u64, region: u64| {
        let units = keys.div_ceil(UNIT_ENTRIES);
        let pass_ns = units * paced_unit;
        let charge = 8 * pass_ns / (3 * (region - margin));
        (units, pass_ns / 10_000_000, charge)
    };
    let (mid, large) = (charged(8_000_000, kept), charged(20_000_000, kept));
    let over = [8_000_000, 20_000_000].map(|keys| charged(keys, long).2);
    assert!(over.iter().all(|charge| *charge < wait * 1_000));
    let unpaced = |region: u64| wait * 1_000 * 3 * (region - margin) / 8 / 10_000_000;
    let (unpaced, longer) = (unpaced(kept), unpaced(long));
    page.states(&format!(
        "A tenure that turns takes its region's blocks, less the {} that a pass starts ahead, over the time of \
         two passes",
        grouped(margin)
    ));
    page.states(&format!(
        "over a region of {} blocks an owner of 8,000,000 keys, whose pass of {} units is counted at {}.{:02} s, \
         is charged {} microseconds a block, and one of 20,000,000 keys, {} units and {}.{:02} s, is charged {}: {} \
         and {} blocks a second, where the age of {wait} microseconds seals {}. Over the {} blocks that a new \
         volume of 64 GiB or more lays out for either, both are charged less than the age. An owner whose pass is \
         counted under {}.{:02} s over the shorter region, or under {}.{:02} s over the longer, is charged less than \
         the kind's age and seals as before.",
        grouped(kept),
        grouped(mid.0),
        mid.1 / 100,
        mid.1 % 100,
        grouped(mid.2 / 1_000),
        grouped(large.0),
        large.1 / 100,
        large.1 % 100,
        grouped(large.2 / 1_000),
        grouped(1_000_000_000 / mid.2),
        grouped(1_000_000_000 / large.2),
        grouped(1_000_000 / wait),
        grouped(long),
        unpaced / 100,
        unpaced % 100,
        longer / 100,
        longer % 100
    ));
    let (rest_ns, most_ns) = (
        u64::from(ebs.limits.rest_ns),
        u64::from(SUFFIX.limits.rest_ns),
    );
    assert_eq!(u64::from(nvme.limits.rest_ns), most_ns);
    page.states(&format!(
        "and at the most the cap of its device's kind: {} milliseconds on an NVMe device and a rotating disk, \
         {} on an EBS volume",
        most_ns / 1_000_000,
        rest_ns / 1_000_000
    ));
    let counted = |charge_ns: u64| charge_ns * 3 * blocks / 8 / 10_000_000;
    let (aged, capped) = (counted(gather), counted(rest_ns));
    page.states(&format!(
        "On an EBS volume, whose age is two milliseconds, an owner over {} blocks whose pass is counted under \
         {}.{:02} s is charged less than that age and seals as before, and one whose pass is counted at {}.{:02} \
         s is charged the cap of {} milliseconds.",
        grouped(delta),
        aged / 100,
        aged % 100,
        capped / 100,
        capped % 100,
        rest_ns / 1_000_000
    ));
    page.states(&format!(
        "the tenure seals up to {} blocks a second, more than its pace counts for a pass",
        1_000_000_000 / rest_ns
    ));
    let (above, step, ahead) = (SUFFIX.limits.uncertified, SUFFIX.step, SUFFIX.margin);
    let wide = (nvme.limits.uncertified, nvme.step, nvme.margin);
    assert_eq!(wide, (above, step, ahead));
    let small = super::super::SUFFIX_SMALL;
    let threshold = 2 * (step + ahead) + above;
    assert!(sized(GIB, 255, 4096).delta_blocks < threshold && threshold <= least);
    let queue = SUFFIX.limits.queue_blocks;
    let hdd = bounds(Some(Hdd));
    let waiting = hdd.limits.queue_blocks;
    // The row of an NVMe device, where the region holds it: a sizing of 2,048 keys is the least.
    let row = bounds_at(Some(Nvme), 4096);
    let held = 2 * (row.step + row.margin) + row.limits.uncertified;
    let just = (
        sized(GIB, 2047, 4096).delta_blocks,
        sized(GIB, 2048, 4096).delta_blocks,
    );
    assert!(just.0 < held && held <= just.1, "{just:?} about {held}");
    assert_eq!((row.step, row.margin), (held / 4, held / 8));
    assert_eq!(bounds_at(Some(Nvme), 2048), row);
    assert_eq!(bounds_at(Some(Nvme), 2047).limits.uncertified, above);
    page.states(&format!(
        "An NVMe device holds {} and {} where its delta region holds {} blocks or more, a sizing of 2,048 keys \
         or more: it reserves {} blocks at a step, asks its store steps {} blocks ahead of each bound, and its \
         roll is due {} blocks ahead of the last.",
        grouped(row.limits.uncertified),
        row.limits.queue_blocks,
        grouped(held),
        grouped(row.step),
        grouped(row.margin),
        grouped(row.margin)
    ));
    page.states(&format!(
        "A region that does not hold its kind's row keeps {above}, {step} and {ahead} from {} blocks \
         (`SUFFIX`), with a queue of {queue} and on a rotating disk of {waiting}, and {}, {} and {} below, a \
         sizing of fewer than 256 keys (`SUFFIX_SMALL`)",
        grouped(threshold),
        small.limits.uncertified,
        small.step,
        small.margin
    ));
    let turning = bounds_at(Some(Hdd), 4096);
    assert_eq!(bounds_at(Some(Hdd), 2048), turning);
    assert_eq!(bounds_at(Some(Hdd), 2047), hdd);
    assert_eq!(
        (turning.limits.uncertified, turning.step, turning.margin),
        (row.limits.uncertified, row.step, row.margin)
    );
    page.states(&format!(
        "A suffix step reserves the log {} blocks above its head, and the owner sends a step ahead of its period \
         once the head stands within {} blocks of the reserved end (`suffix_bounds` in \
         `crates/kestrike/src/host/plan.rs`; `Duties::needed` in `crates/kestrike/src/host/duties.rs`). Those \
         are the counts of a delta region of {} blocks or more. In a smaller one of {} blocks or more the two \
         are {step} and {ahead} (`SUFFIX`), in one of fewer {} and {} (`SUFFIX_SMALL`)",
        grouped(row.step),
        grouped(row.margin),
        grouped(held),
        grouped(threshold),
        small.step,
        small.margin
    ));
    page.states(&format!(
        "A rotating disk holds {} and {} over such a region, with the step and the margin of an NVMe device, \
         and {above} and {waiting} over a smaller one of {} blocks or more.",
        grouped(turning.limits.uncertified),
        grouped(turning.limits.queue_blocks as u64),
        grouped(threshold)
    ));
    assert_eq!(
        (hdd.limits.uncertified, hdd.step, hdd.margin),
        (above, step, ahead)
    );
    assert_eq!(bounds_at(Some(Ebs), 2048), volume);
    let smaller = format!("{} to {} blocks", grouped(threshold), grouped(held - 1));
    let (wide, small_ahead) = (grouped(row.margin), small.margin);
    for sentence in [
        format!(
            "In a delta region of {smaller} that distance is {ahead} blocks, and in a smaller one {small_ahead}."
        ),
        format!(
            "In a delta region of {smaller} each {wide} of this paragraph reads {ahead}, and in a smaller one \
             {small_ahead}."
        ),
        format!(
            "A checkpoint pass is due {wide} blocks, {ahead} in a delta region of {smaller} and {small_ahead} in a \
             smaller one, and the blocks that a pass lets in ahead of the last block"
        ),
    ] {
        page.states(&sentence);
    }
    assert_eq!(bounds_at(Some(Ebs), 2047), ebs);
    assert_eq!(
        (volume.limits.uncertified, volume.step, volume.margin),
        (row.limits.uncertified, row.step, row.margin)
    );
    assert_eq!(
        (
            ebs.limits.uncertified,
            ebs.limits.queue_blocks,
            ebs.step,
            ebs.margin
        ),
        (above, queue, step, ahead)
    );
    let sent = crate::storage::AttachShape::suffix_queue_of(Ebs, true);
    assert_eq!((queue, volume.limits.queue_blocks, sent), (8, 8, 32));
    page.states(&format!(
        "An EBS volume holds {} and {queue} over such a region, with the step and the margin of an NVMe device, \
         and {above} and {queue} over a smaller one of {} blocks or more. An EBS volume whose two \
         rates are both stated queues {sent} over a region of {} blocks or more.",
        grouped(volume.limits.uncertified),
        grouped(threshold),
        grouped(held)
    ));
    // The figures of one run a form of the plan's owner, with the room of 16 blocks asked and with none.
    let run = crate::storage::device::AttachShape::suffix_run(Hdd);
    let held = crate::storage::device::AttachShape::suffix_wait_ns(Hdd) / 1_000_000;
    page.states(&format!(
        "On a rotating disk one write command carries up to {run} sealed blocks"
    ));
    page.states(&format!(
        "A sealed block waits up to {held} milliseconds for more and goes at once when {run} blocks wait"
    ));
    assert_eq!(crate::storage::device::AttachShape::suffix_wait_ns(Nvme), 0);
    page.states(&format!(
        "On an NVMe device, and on an EBS volume where both of its rates are stated, one write command carries up \
         to {} sealed blocks, and a sealed block waits for no further block: a command goes when the one before it \
         ends, with the blocks that are sealed then",
        crate::storage::device::AttachShape::suffix_run(Nvme)
    ));
    assert_eq!(
        crate::storage::device::AttachShape::suffix_run(Ebs),
        crate::storage::device::AttachShape::suffix_run(Nvme)
    );
    page.states(&format!(
        "The queue is {queue} blocks on an EBS volume and {sent} where both of its rates are stated and its delta \
         region holds its row"
    ));
    page.states(&format!(
        "A plan on a rotating disk whose delta region holds 8,192 blocks or more lets {} sealed blocks await their \
         write, and {} where it holds {} or more, where a plan on an EBS volume lets {queue}, and {sent} where both \
         of its rates are stated and its region holds 8,192 blocks or more",
        grouped(bounds_at(Some(Hdd), 4_096).limits.queue_blocks as u64),
        hdd.limits.queue_blocks,
        grouped(threshold),
    ));
    let span = crate::storage::checkpoint::SuffixBounds::least_region() - 1;
    page.states(&format!(
        "A PUT is granted, and its client sends its bytes, while the journal has room ahead of its reserved end \
         for a record of the widest body, {span} blocks, for each PUT that holds a grant and for itself, and one \
         block more. The last {span} blocks ahead of each end of a tenure's journal therefore record removals \
         alone. A PUT that finds that room short waits for it while its client asks, until 3 ms ahead of its own \
         deadline, and then ends failed with none of its bytes sent but those ahead of READY; where one step of the store can record the room, the wait makes that step due. A step of \
         {} blocks holds {} grants at once, a step of {step} blocks {} and a step of {} blocks {}",
        small.step,
        (small.step - 1) / span,
        (step - 1) / span,
        grouped(row.step),
        (row.step - 1) / span
    ));
    let (kept, part) = crate::storage::INVALIDATE_ROOM;
    let [
        long,
        short,
        earlier,
        tagged_long,
        tagged_short,
        tagged_earlier,
    ] = crate::storage::INVALIDATES_A_BLOCK
        .map(|(_, _, _, a_block)| grouped(kept * a_block as u64));
    page.states(&format!(
        "A checkpoint pass alone raises the journal's capacity. Ahead of it a PUT's grant also leaves one block in \
         {part} of the region for INVALIDATEs, {kept} at the most, and an eviction or an expiry is refused where it \
         would take one of those or a granted PUT's {span}. A region of fewer than {part} blocks leaves none. In a \
         larger one, while the journal has no more blocks below its capacity than those and {span}, the flush interval \
         alone seals no open block that holds INVALIDATEs alone. {kept} full blocks take at least {long} INVALIDATEs. On \
         `nvme` they take at least {short} where the running session stored each object, and at least {earlier} where an \
         earlier one did, as behind a restart or a roll. On `nvme` and `hdd` a \
         device whose atomic unit is below 4,096 bytes gets a tag in each sector of a block behind the first, so {kept} \
         full blocks take fewer: at least {tagged_long} on `hdd`, and on `nvme` at least {tagged_short}, or \
         {tagged_earlier} where an earlier session stored each object. Plan a mix of the two sessions with the count of \
         the earlier one \
         (`storage::recovery::suffix_invalidate_room_tests::the_kept_blocks_take_54_invalidates_each_and_158_or_120_in_the_short_form_and_a_replay_reads_each`).",
    ));
    let oldest_ns = row.limits.oldest_ns;
    assert!(oldest_ns.is_power_of_two());
    assert_eq!(
        oldest_ns / 60_000_000_000,
        18,
        "the page says the bound in whole minutes"
    );
    for each in [&SUFFIX, &small, &nvme, &hdd, &turning, &ebs, &volume] {
        assert_eq!(each.limits.oldest_ns, oldest_ns);
    }
    page.states(&format!(
        "The journal takes no record, an INVALIDATE's included, while the oldest block that is not yet durable took \
         its first record longer ago than the stall bound of `1 << {}` nanoseconds, about eighteen minutes (`Stalled`).",
        oldest_ns.ilog2()
    ));
    page.states(&format!(
        "so a plan can lose the records of {} blocks that way where its region holds its kind's row, of \
         {above} over a smaller region of {} blocks or more and of {} in the smallest region",
        grouped(row.limits.uncertified),
        grouped(threshold),
        small.limits.uncertified
    ));
    let share = crate::storage::AttachShape::free_slot_share(Nvme);
    let cap = super::super::SLOT_SHARE * super::super::FREE_SLOTS_MOST / share;
    let held = |short: bool| {
        let rows = crate::storage::FILLS_A_BLOCK.into_iter();
        rows.filter(move |(_, shortened, ..)| *shortened == short)
    };
    // What a cut takes and what removals hold are bounds, so each form counts the fullest block.
    let most = |short: bool| held(short).map(|(.., (_, most))| most).max();
    let (long, short) = (most(false), most(true));
    let (long, short) = (
        long.expect("a long form") as u64,
        short.expect("a short form") as u64,
    );
    let fills = short * row.limits.queue_blocks as u64;
    let gathered = long * turning.limits.queue_blocks as u64;
    assert_eq!(crate::storage::AttachShape::free_slot_share(Hdd), share);
    page.states(&format!(
        "On an NVMe device and a rotating disk it is one slot in {share}, up to {}: {} at 1,000,000 \
         keys, where the removals of a full journal queue of {} blocks on `nvme` hold {} slots at {short} fills a block and \
         those of {} blocks on a rotating disk {} at {long}, each above the share",
        grouped(cap as u64),
        grouped((1_000_000 + u64::from(super::super::SPARE)) / share as u64),
        row.limits.queue_blocks,
        grouped(fills),
        grouped(turning.limits.queue_blocks as u64),
        grouped(gathered)
    ));
    page.states(&format!(
        "A start reads those blocks beside its replay: {} blocks are {} bytes, read at the device's pace, \
         and in 42 ms under a part of 200 MB a second where owners divide a drive.",
        grouped(row.limits.uncertified),
        grouped(row.limits.uncertified * 4096)
    ));
    page.states(&format!(
        "at most {} on an NVMe device, {} fills where a block holds {short}, {} on a rotating disk, {} fills where a block \
         holds {long}, and {queue} blocks on an EBS volume, {} fills, or {sent} and {} where both of its rates are stated \
         and its region holds 8,192 blocks or more",
        row.limits.queue_blocks,
        grouped(fills),
        grouped(turning.limits.queue_blocks as u64),
        grouped(gathered),
        long * queue as u64,
        long * sent as u64
    ));
    page.states(&format!(
        "Simulated cases of `host::plan::tests::flush` hold the row of an NVMe device at 97,000 fills \
         a second, a REMOVE and an INSERT each with blocks sealed at {wait} microseconds. One block write of 5 ms or of \
         20 ms refuses no fill, and neither does a store that answers in 20 or in 50 ms. A queue of 8 blocks refuses \
         fills behind the write of 5 ms, and a row of {above} blocks beside the store of 20 ms."
    ));
    page.states(
        "Removals alone, 20 microseconds apart, share a block by 14 on `nvme` and by 2 on `hdd`, and on `ebs` each full \
         block holds 54 of them.",
    );
    page.states(&format!(
        "On an EBS volume the row of {} bounds the store's time too",
        grouped(crate::storage::AttachShape::suffix_uncertified(
            DeviceKind::Ebs
        ))
    ));
    page.states(
        "Where the device answers a block's write in 500 microseconds the records gather behind the write in flight at \
         either age, so the rotating disk keeps its age.",
    );
    page.states(&format!(
        "In simulation the bounds of {} blocks failed more PUTs behind their bytes than those of {above}, and refused \
         more removals beside GETs.",
        small.limits.uncertified
    ));
    let (room, taken, run) = (delta_room() as u64, 16 + 72 + 8, 65);
    let fixed = (2 * 56 + 255 * 48) * 436 + 1_024 * (96 + 64) + 32 * 262_144;
    let replayed = |blocks: u64, slots: u64| {
        let (mut left, mut sum) = (blocks * room, 0);
        let kinds = [
            (56, 8, slots),
            (48, 8, 1 << 18),
            (300, run, slots),
            (212, run, 3 * slots),
            (136 - 56, 57 - 8, slots),
        ];
        for (held, payload, most) in kinds {
            let count = left.div_ceil(payload).min(most);
            sum += count * held;
            left = left.saturating_sub(count * payload);
        }
        sum + 192 * blocks + fixed
    };
    let slots = |keys: u64| u64::from(sized(64 * GIB, keys, 1024).layout.entries);
    let (few_keys, many_keys) = (480_000, 1_834_944);
    let longer = 65_539;
    page.states(&format!(
        "A replay is charged for what the records of its blocks can leave standing: 56 bytes for a removal that \
         names an entry of the checkpoint, at most one for each of its entries, 262,144 extents of 48 bytes for \
         publications of more extents than one, then 300 bytes for a publication of one extent that can live, at \
         most one a slot, 212 for a publication past the slots that no removal names, at most the slots again for \
         each suffix behind the first, and 80 more for a removal that states a whole identity. It counts them in \
         that order as far as the blocks' payload holds them, 8 bytes of it a removal and an extent, {run} a \
         publication and 49 more a whole identity, and adds 192 bytes a block and {} bytes.",
        grouped(fixed)
    ));
    let third = 262_147;
    let kinds = [None, Some(DeviceKind::Nvme), Some(DeviceKind::Hdd)];
    let started = |keys: u64, kind: Option<DeviceKind>| {
        let config = configured(64 * GIB, keys, 1_024, 1 << 30).expect("the sizing configures");
        let mapped = kind.map(crate::host::recover_reach_tests::mapped);
        let plan = Plan::starting(&config, CpuSet::empty(), mapped.as_ref());
        plan.expect("the sizing plans")
    };
    for keys in [few_keys, many_keys] {
        let asked = kinds.map(|kind| grouped(on_aarch64(started(keys, kind).allowance()) as u64));
        let held = u64::from(started(keys, None).layout().entries);
        page.states(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            grouped(keys),
            asked[0],
            asked[1],
            asked[2],
            grouped(replayed(delta, held)),
            grouped(replayed(longer, held)),
            grouped(replayed(third, held))
        ));
    }
    let regions = [few_keys, many_keys].map(|keys| {
        kinds.map(|kind| crate::failover::records::delta_blocks(&started(keys, kind).layout()))
    });
    assert_eq!(
        regions,
        [[delta, third, longer], [longer, third, longer]],
        "the region that a new volume of each kind lays out at the table's two counts"
    );
    page.states(
        "Each cell is of a new volume. The `ebs` column is of the first region at 480,000 keys and of the second \
         at 1,834,944, the `nvme` column is of the third and the `hdd` column of the second.",
    );
    let share = BUDGET as u64 / 5;
    page.states(&format!(
        "A full delta region in four suffixes is {} bytes of a warm start's charges at 1,000,000 keys, and the \
         coverage's share {}.",
        grouped(replayed(delta, slots(1_000_000))),
        grouped(share)
    ));
    let budget = BUDGET as u64;
    let allowed =
        |keys: u64| on_aarch64(new_volume(64 * GIB, keys, 1024).unwrap().allowance) as u64;
    let most = most_keys(64 * GIB, 1024);
    assert_eq!([allowed(4_096), allowed(1_000_000)], [budget; 2]);
    page.states(&format!(
        "On a volume of 64 GiB with objects of 1,024 bytes the allowance is {} bytes at 4,096 keys and at \
         1,000,000, and {} at {}, the most keys the absent `engine_bytes` admits there. An owner of 1,000,000 \
         keys or fewer that states no rate asks what it asked under the earlier charge.",
        grouped(budget),
        grouped(allowed(most)),
        grouped(most)
    ));
    page.states(&format!(
        "A block holds {} bytes of records with their part headers: a publication takes {taken} of them, a \
         removal 73 and a replacement 153.",
        grouped(room)
    ));
    page.states(
        "In simulation such a tenure starts fewer passes a minute than one that holds its records to the room of 1,027 \
         blocks, takes more fills a second and refuses fewer.",
    );
    page.states(&format!(
        "each {} blocks of a region of {} end a tenure in a restart",
        grouped(delta - margin),
        grouped(delta)
    ));
    let least_s = ROLL_LEAST_US / 1_000_000;
    let rates = [delta, lab, least].map(|blocks| blocks / least_s);
    page.states(&format!(
        "records in {least_s} seconds: {} blocks a second over {} blocks, {} at 1,024 keys and {} at 256 keys",
        rates[0],
        grouped(delta),
        rates[1],
        rates[2]
    ));
    let halves = [delta, lab, least].map(|blocks| blocks / (2 * least_s));
    page.states(&format!(
        "so such an owner acknowledges {}, {} and {} of those changes a second",
        halves[0], halves[1], halves[2]
    ));
    page.states(&format!(
        "took 200 changes a second, a block each, through {}, {} and {} blocks with no change refused and no roll",
        grouped(8 * few),
        grouped(3 * least),
        grouped(lab + 2_000)
    ));
    page.states(&format!(
        "The agent calls an owner unhealthy once its last status is older than {} seconds. A start renews that status \
         while its commands complete, for {} s at the most.",
        crate::host::agent::RESTART_GRACE_US / 1_000_000,
        crate::host::agent::PROGRESS_US / 1_000_000
    ));
    let (slots, ceiling) = (
        u64::from(example.layout.slots),
        plan.capture.time_ceiling_ns / 1_000_000_000,
    );
    page.states(&format!("The layout holds {slots} checkpoint slots"));
    assert_eq!(slots, 4, "a quarter of the region for each slot");
    page.states(&format!(
        "The capture ceiling of {ceiling} seconds starts a pass once a restart would replay more blocks from the \
         tenure's own checkpoint than the delta region holds for each slot, a quarter of the layout's delta \
         blocks"
    ));
    page.states(&format!(
        "{} of {} blocks, {} of 65,539 and {} of 262,147, {} at 256 keys and {} at 64 keys.",
        grouped(delta / slots),
        grouped(delta),
        grouped(65_539 / slots),
        grouped(262_147 / slots),
        least / slots,
        few / slots
    ));
    page.states(&format!(
        "A tenure on an empty volume publishes at its open, and so does one that opens with its capacity more \
         than {} blocks under its last block.",
        grouped(margin)
    ));
    // The roll comes due `margin` blocks before the last delta block. The preceding checkpoint pass admits one
    // block.
    let tenure = delta - margin - 1;
    let tenths_s = (tenure * 10 + 3) / 6;
    let tenure_s = format!("{}.{}", grouped(tenths_s / 10), tenths_s % 10);
    page.states(&format!(
        "So an owner that rolls under a steady load restarts once for each region of delta blocks that its \
         changes fill ([How a tenure ends](#how-a-tenure-ends)): each {} minutes at 6 blocks a second over {} blocks, \
         and about every {} seconds where no standby is named and each tenure fills its blocks.",
        (tenure / 6 + 30) / 60,
        grouped(delta),
        ROLL_LEAST_US / 1_000_000
    ));
    page.states(&format!(
        "Over a region of {} blocks and at changes of a block each a tenure ends {} blocks behind its open, \
         {tenure_s} s at 6 blocks a second.",
        grouped(delta),
        grouped(tenure)
    ));
    let [_, second, third, _] = AttachShape::REGIONS;
    let from = |region: u64| grouped(region / slots / ceiling + 1);
    page.states(&format!(
        "passes run back to back where each lets in more than a quarter of the region's blocks. A pass of just \
         {ceiling} seconds does so from {} blocks a second on over the {} of a volume that an earlier build laid \
         out, from {} on over a region of {} and from {} on over one of {}, and a longer pass at fewer",
        from(delta),
        grouped(delta),
        from(second),
        grouped(second),
        from(third),
        grouped(third)
    ));
    page.states(&format!(
        "Where the record names none it starts {} seconds or more behind the tenure's open",
        ROLL_LEAST_US / 1_000_000
    ));
    let (wait_s, cap_s) = (
        crate::host::supervise::BACKOFF_US / 1_000_000,
        crate::host::supervise::BACKOFF_CAP_US / 1_000_000,
    );
    page.states(&format!(
        "Behind a planned end of an incarnation that ran {} seconds or longer the supervisor starts the next one \
         with no wait. Behind a planned end of a shorter run it waits {wait_s} second, and behind every other end \
         {wait_s} second that doubles to {cap_s} over ends in a row",
        ROLL_LEAST_US / 1_000_000
    ));
    page.states(&format!(
        "the checkpoint grows with the objects that rest and the delta blocks with `keys_max`, up to {}, {} or {} \
         by the volume's kind, bytes and rate ([The delta region of a volume](#the-delta-region-of-a-volume))",
        grouped(delta),
        grouped(65_539),
        grouped(262_147)
    ));
    let residents = [4_096_u64, 131_072, 917_504];
    let units = residents.map(|residents| 1 + residents.div_ceil(UNIT_ENTRIES));
    let run = 262_144 / 4_096;
    let commands = units.map(|units| 2 * units.div_ceil(run));
    page.states(&format!(
        "A pass writes one unit and one more for each {UNIT_ENTRIES} residents and reads each back, one command \
         at a time, in commands of up to {run} units on an EBS volume: {} commands for {} residents, {} for {} \
         and {} for {}. The recovery share of 64 MiB a second admits the units of the larger two in 0.4 and 2.7 \
         seconds, beside the walk of the pool's slots.",
        grouped(commands[0]),
        grouped(residents[0]),
        grouped(commands[1]),
        grouped(residents[1]),
        grouped(commands[2]),
        grouped(residents[2])
    ));
    assert_eq!(commands, [4, 100, 700]);
    let runs = (1 + 1_532_000_u64.div_ceil(UNIT_ENTRIES)).div_ceil(run);
    let tenths_of = |commands: u64| (commands * 22 + 500) / 1_000;
    page.states(&format!(
        "At either rate the write of each run goes beside the read-back of the run ahead of it, so the pass has two \
         commands out: where a command takes 2.2 ms, the {} runs of {} objects take 1.3 seconds, and 2.6 one \
         command at a time.",
        grouped(runs),
        grouped(1_532_000)
    ));
    assert_eq!(
        (runs, tenths_of(runs + 1), tenths_of(2 * runs)),
        (584, 13, 26)
    );
    let asked = crate::storage::AttachShape::pass_share(DeviceKind::Ebs).1 / (run * 4_096);
    assert_eq!(asked, 1_024);
    page.states(&format!(
        "The second command takes a place of the fills' writes while it is out. A pressed pass asks up to {} \
         commands of {} bytes a second. Under some 2,000 stated operations a second the pass and the uploads \
         together can ask more than the volume carries, and the pass holds uploads back",
        grouped(asked),
        grouped(run * 4_096)
    ));
    let ebs = AttachShape::facts(DeviceKind::Ebs);
    assert!(ebs.read_parts > 1 && ebs.side_by_side);
    page.states(
        "so a read's commands take read commands that stand free. On `ebs` a read that finds fewer free than it has \
         commands waits until it finds them all, the reads that come later wait behind it, and its commands then \
         leave together, ahead of each of them.",
    );
    page.states(
        "On a simulated volume of 2.2 ms a unit command an owner of 1,532,000 objects that writes 2,400 blocks a second \
         has room for a volume that stalls for a second beside the pass (`host::plan::tests::pace`).",
    );
    let tenths = |share: u64| units.map(|units| (2 * units * 4_096 * 10 + share / 2) / share);
    assert_eq!(
        tenths(crate::storage::AttachShape::SHARED_PASS.0),
        [0, 4, 27],
        "tenths of a second for the units written and read back at 64 MiB a second"
    );
    let (paced, _) = crate::storage::AttachShape::pass_share(DeviceKind::Nvme);
    let pressed = crate::storage::AttachShape::pressed_share(DeviceKind::Nvme, None, 0);
    assert_eq!((tenths(paced), tenths(pressed)), ([0, 1, 9], [0, 0, 3]));
    let nvme = crate::storage::AttachShape::expected_grant(DeviceKind::Nvme) / 4_096;
    page.states(&format!(
        "On an NVMe device a command carries up to {nvme} units and the share is {} MB a second, which admits \
         the units of the larger two in 0.1 and 0.9 seconds.",
        paced / 1_000_000
    ));
    page.states(
        "the pass then goes on at its pressed pace, under 0.1 and 0.3 seconds for the same units, and a journal block \
         is charged three eighths of its bytes, the part that a unit is charged.",
    );
    let of_length =
        |gib: u64| crate::storage::AttachShape::pressed_share(DeviceKind::Hdd, None, gib * GIB);
    let (_, own) = crate::storage::AttachShape::pass_share(DeviceKind::Hdd);
    assert!(
        of_length(9_309) == own && of_length(9_310) > own,
        "the longest volume whose pressed pass keeps the kind's share"
    );
    assert!(
        of_length(12_799) < of_length(12_800) && of_length(12_800) == of_length(16_384),
        "the shortest volume with the most"
    );
    let evicting = || held(false).map(|(.., uploads)| uploads);
    let least = evicting()
        .map(|(least, _)| least)
        .min()
        .expect("a long form");
    let most = evicting().map(|(_, most)| most).max().expect("a long form");
    page.states(&format!(
        "On a rotating disk a command carries up to {} units, 1 MiB, which an `st1` volume counts as one operation. \
         A pressed pass there goes at {} MiB a second on a volume of up to 9,309 GiB and faster with the length \
         from there on, at {} from 12,800 GiB on. One that nothing presses or waits for goes at {}: one write and \
         one read-back a second. Each read-back but the last leaves in one turn with the write of the run behind \
         it. The two lie side by side on the disk, so a pass comes between the fills once for each run and not \
         twice, and a command behind it waits for up to 2 MiB. A long load of uploads stops when two passes over \
         its table, one behind the other, outlast the journal. Many small objects come there first. A volume that \
         is full and evicts comes there with objects of every size, since each eviction writes a record to the \
         journal as well. A pressed pass on a longer volume carries more of such a load. Behind that point PUTs \
         wait for seconds at a time and some are refused (measured; the records have the SHA-256 \
         `726b2abf7ad6209ad29c28ff509a7e8cba50aac5f04508e64b458c518f7145cf` and \
         `68524d433a256b40bfbfa76a7164a5e7eac7656dce1d1f65f3af34ce9a00f53f`). The line `journal` of \
         `kestrike-inspect plan` gives the blocks a second that two passes over a full table of your keys leave \
         room for. On a rotating disk a block holds {least} to {most} uploads of one extent each where each evicts \
         an object, so a full volume takes {least} times the line's blocks in uploads a second. That is the edge \
         where each upload evicts one object. A large upload that meets older small objects evicts many of them, \
         and each writes a record of its own. Where many small objects lie together in the log, as an import of \
         them leaves them, uploads wait and some are refused far below that edge. The same objects spread among the \
         large ones did not come there (measured; the record has the SHA-256 \
         `d015e2914ce16ac327dbf3e668f80b757aaf70fe087545d3cb0637b2fcbab29c`). For `hdd` the line \
         counts a pressed pass at 64 MiB a second at every length, and it leaves the wait for each unit command \
         out, so a volume carries less than the line says where the pass goes at that pace. On an EBS volume a pass goes on \
         at twice its share once the journal has less than half of its region left to its capacity, and at {} MiB a \
         second, four times its share, once it has less than a quarter left or at most the blocks a paced pass lets \
         in.",
        (1 << 20) / IO_UNIT,
        own >> 20,
        of_length(12_800) >> 20,
        crate::storage::AttachShape::pass_spread(DeviceKind::Hdd).unwrap() >> 20,
        crate::storage::AttachShape::pass_share(DeviceKind::Ebs).1 >> 20
    ));
    let rotating = crate::storage::AttachShape::expected(DeviceKind::Hdd, 8_192).buffer_bytes;
    let run = crate::storage::AttachShape::maintenance_bytes(DeviceKind::Hdd, rotating);
    assert_eq!(run, 1 << 20, "premise: a run on a rotating disk");
    let stated = 4_194_304_000;
    let (_, upper) = crate::storage::AttachShape::pass_share_stated(DeviceKind::Ebs, Some(stated));
    page.states(&format!(
        "On a volume that states its bytes a second the upper of the two rates is an eighth of them where that is \
         more than 256 MiB, and the lower one half of the upper: {} and {} bytes a second on a volume of {}.",
        grouped(upper),
        grouped(upper / 2),
        grouped(stated)
    ));
    page.states(
        "A PUT that comes then is held first. It waits for the room that a pass gives back, while its client asks, \
         until 3 ms ahead of its own deadline, with none of its bytes sent but those ahead of READY. Where no room \
         comes it is refused with the status `ObjectPressure`.",
    );
    assert_eq!(
        [DeviceKind::Ebs, DeviceKind::Hdd].map(crate::storage::AttachShape::pass_share),
        [(64 << 20, 256 << 20), (64 << 20, 64 << 20)]
    );
    let carried = |keys: u64, new: bool| {
        let config = configured(64 * GIB, keys, 1_024, 4 * GIB).unwrap();
        let charge = |config: &Config| {
            let plan = match new {
                true => Plan::starting(config, CpuSet::empty(), None),
                false => standing(config),
            };
            let plan = plan.expect("the sizing plans");
            let rate = plan.region_blocks_a_second();
            (
                Sizing::planned(config, None, plan, false).expect("the plan's figures"),
                rate,
            )
        };
        let engine_bytes = (charge(&config).0.engine_charge as u64).max(ENGINE_BYTES);
        let (sizing, rate) = charge(&Config {
            engine_bytes,
            ..config
        });
        let above = sizing.allowance - on_aarch64(sizing.allowance);
        let budgets = sizing.budgets - above as u64;
        (sizing.delta_blocks, engine_bytes, budgets, rate)
    };
    for keys in [1_000_000, 4_000_000, 12_000_000] {
        let held = crate::storage::AttachShape::REGIONS.map(|most| {
            let config = configured(64 * GIB, keys, 1_024, 4 * GIB).unwrap();
            let form = super::super::Form { most, top: true };
            let plan = Plan::regioned(&config, CpuSet::empty(), None, form);
            let plan = plan.expect("the sizing plans");
            let blocks = crate::failover::records::delta_blocks(&plan.layout());
            assert_eq!(blocks, most + 3, "{keys} keys");
            (
                on_aarch64(plan.allowance()) as u64,
                plan.region_blocks_a_second(),
            )
        });
        let [short, long, longest, _] = held;
        page.states(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            grouped(keys),
            grouped(short.0),
            grouped(long.0),
            grouped(longest.0),
            grouped(short.1),
            grouped(long.1),
            grouped(longest.1)
        ));
    }
    page.states(&format!(
        "Where one pass follows another, two pressed passes fill the {} blocks of a table of {} keys at {} \
         blocks a second on a volume that states no rate",
        grouped(delta),
        grouped(960_920),
        grouped(carried(960_920, false).3)
    ));
    page.states("The entry below on the journal's region holds what a simulated owner took.");
    page.states(
        "In simulated cases of `host::plan::tests::pace` the journal took the records of each fill for 20 seconds at these \
         rates over this region, beside a store of 20 ms a call. The objects are a count that the case gives the pass, \
         which walks the slots faster than the plan does. No client's PUT ran there:",
    );
    page.states(
        "| Objects given to the pass | Blocks a second | | --- | --- | | 1,500,000 | 3,500 | | 1,532,000, with unit \
         commands of 2.2 ms | 3,400 | | \
         3,000,000, with unit commands of 0.5 ms, on a volume that states 256,000 operations and 4,194,304,000 bytes a \
         second | 3,200 |",
    );
    let runs = [false, true].map(|stated| AttachShape::suffix_run_of(DeviceKind::Ebs, stated));
    assert_eq!(runs, [1, 16]);
    page.states(&format!(
        "The first two rows are of a journal that sends one block a command. An owner that states both rates, as in the \
         third, sends up to {}",
        runs[1]
    ));
    page.states(
        "On one volume under a high load, beside passes over 1.53 million objects, the journal had no room for some of \
         the PUTs, and at half of the volume's rate none was refused",
    );
    assert_eq!(
        [65_536, 262_144].map(|region| (region / 2 * 10_u64).div_ceil(4_150)),
        [79, 316],
        "tenths of a second"
    );
    page.states(
        "7.9 s at 4,150 blocks a second on an NVMe device over a region of 65,536 blocks and 31.6 s over one of \
         262,144, and no new volume takes a longer one.",
    );
    let half = 65_536_u64 / 2;
    // By hand: a million objects are 24,391 units of 41, each 20,480 ns at 400 MB a second, and 4,250 ns an object.
    assert_eq!(AttachShape::pass_slot_ns(DeviceKind::Nvme), 4_250);
    let million_ns = 24_391 * 20_480 + 4_250_000_000_u64;
    let products = [half, 262_144 / 2].map(|blocks| blocks * 1_000_000_000 / million_ns);
    assert_eq!(products, [6_899, 27_596]);
    assert_eq!(AttachShape::DRIVE_BLOCKS, 4_800);
    assert_eq!(
        [1_200, 2_400, 4_800].map(|blocks| products.map(|product| product * 10 / blocks)),
        [[57, 229], [28, 114], [14, 57]],
        "tenths of a million objects an owner"
    );
    let owners = products.map(|product| (1..).find(|each| 79 * 4_800 <= product * each * each));
    assert_eq!(
        owners,
        [Some(8), Some(4)],
        "the owners of 79 million objects that write 4,800 blocks a second, each with an equal part of both"
    );
    assert_eq!(
        products[1] / 20,
        1_379,
        "the blocks a second at 20,000,000 keys"
    );
    assert_eq!(
        (262_144_u64 * 4_096).div_ceil(1_000_000),
        1_074,
        "the bytes of the longer region in MB"
    );
    // Tenths of a million objects, cut, that two passes of the plan's rule leave room for at the blocks a second of a kind,
    // over the region of a small volume and over the next longer one.
    let fitting = [
        (DeviceKind::Nvme, [65_536, 262_144], 4_800),
        (DeviceKind::Ebs, [16_384, 65_536], 3_300),
        (DeviceKind::Hdd, [65_536, 262_144], 5_818),
    ]
    .map(|(kind, regions, blocks)| {
        let unit_ns = super::super::unit_ns(AttachShape::pass_share(kind).1);
        let each_ns = unit_ns as f64 / 41.0 + AttachShape::pass_slot_ns(kind) as f64;
        regions.map(|region| (region as f64 / 2.0 / blocks as f64 * 1e9 / each_ns / 1e5) as u64)
    });
    assert_eq!(fitting, [[14, 57], [15, 62], [14, 59]]);
    let small = [
        (DeviceKind::Nvme, 14),
        (DeviceKind::Ebs, 15),
        (DeviceKind::Hdd, 14),
    ];
    for (kind, tenths) in small {
        let sizing = Sizing::on_kind(
            15 * GIB,
            1_000_000,
            1_000,
            None,
            None,
            Some(&crate::host::recover_reach_tests::mapped(kind)),
        );
        let sizing = sizing.expect("the owner plans");
        assert_eq!(
            sizing.carried / 100_000,
            tenths,
            "the command prints {kind:?} so"
        );
    }
    page.states(
        "A new volume that is large enough and has the bandwidth lays out the next longer region for these \
         counts ([The delta region of a volume](#the-delta-region-of-a-volume)), which fits \
         four times the objects at the same blocks a second: 5.7 million on `nvme`, 6.2 million on `ebs` and 5.9 \
         million on `hdd`.",
    );
    page.states(
        "**What the journal's region of an `nvme` owner carries.** The region is 65,536 blocks, or 262,144 on a new \
         volume of 64 GiB or more from 335,832 keys on, and two passes have to fit it here as well. The plan counts a \
         pass at 400 MB a second and 4,250 nanoseconds an object. By that count the millions of objects times the \
         blocks a second stay under 6,900 over 65,536 blocks and under 27,600 over the longer region:",
    );
    page.states(
        "| Blocks a second of one owner | Most objects over 65,536 blocks | Over 262,144 | | --- | --- | --- | \
         | 1,200 | 5.7 million | 22.9 million | | 2,400 | 2.8 million | 11.4 million | | 4,800, what the plan counts \
         for a drive at its rate | 1.4 million | 5.7 million |",
    );
    assert_eq!(Split::MOST, 8, "the ranges of one drive");
    page.states(
        "A drive that holds 79 million objects and takes 4,800 blocks a second asks eight owners by the plan's count, \
         which is on the safe side, over the shorter region and four over the longer, each with an equal part of both, \
         and a drive takes eight ranges at the most (`Split::new` in `crates/kestrike/src/failover/identity.rs`).",
    );
    assert_eq!(
        [2_u64, 3].map(|each| products[1] * each * each * 10 / 4_800),
        [229, 517],
        "tenths of a million objects a drive, over the longer region"
    );
    page.states(
        "Each owner takes a network interface, so each of the eight drives of an i9g.48xlarge takes two owners and \
         each of the four of an i9g.24xlarge three",
    );
    page.states(
        "At 4,800 blocks a second for the drive two owners over the longer region carry 22.9 million objects by the \
         same count, and three carry 51.7 million.",
    );
    page.states("A start reads up to 1,074 MB of the longer region back at the drive's pace, and in 5.4 s under a part of 200 MB a second where owners divide the drive.");
    page.states(
        "**What the journal's region of an `hdd` owner carries.** Its region is 65,536 blocks too, and 262,144 on a new \
         volume of 4,370 GiB or more from 335,832 keys on.",
    );
    // One million objects of 41 to a unit, at the 122,071 ns of 64 MiB a second and at the 3,906,250 ns of 2 MiB.
    assert_eq!(
        [122_071, 3_906_250].map(|ns| 24_391_u64 * ns / 10_000_000),
        [297, 9_527]
    );
    // With 840 ns an object beside them a million objects take 3.8174 s, and the halves of the regions over that are
    // 8,583 and 34,335.
    assert_eq!(AttachShape::pass_slot_ns(DeviceKind::Hdd), 840);
    page.states(
        "The units of a pass take 2.98 s for each million objects once the journal or a roll waits for it, and the plan \
         counts 0.84 s beside them. So the millions of objects times the blocks a second stay under 8,500 over the \
         first and 34,300 over the second. Where nothing waits for a pass its units take 95 s.",
    );
    // At 3,906,250 ns for a unit of 41 objects, 9,450,000 objects take 900 s and a third of a second.
    assert_eq!(9_450_000_u64.div_ceil(41) * 3_906_250 / 1_000_000_000, 900);
    page.states(
        "At 9.45 million objects a pass that nothing waits for takes some 900 s. The ticket `checkpoint-stale` fires \
         where the checkpoint that the record names has stood for more than 900 s, so an owner of that many objects \
         or more can fire it inside a sound pass",
    );
    let [on_nvme, on_ebs, on_hdd] =
        fitting.map(|[tenths, _]| format!("{}.{}", tenths / 10, tenths % 10));
    page.states(&format!(
        "| Kind | Region, blocks | Blocks a second | Objects | | --- | --- | --- | --- | | `nvme` | 65,536 | 4,800, \
         what the plan counts for a drive | {on_nvme} million | | `ebs`, no rate stated | 16,384 | 3,300, the most that the \
         plan counts | {on_ebs} million | | `hdd` | 65,536 | 5,818, what the plan counts for a large volume | {on_hdd} million |"
    ));
    page.states(
        "`kestrike-inspect plan` \
         prints the plan's count for the keys it is given, on its line `journal`: the blocks a second \
         that two passes over a full table leave room for (`blocks_a_second`), and the most that the owner seals \
         (`sealed_blocks_a_second`). It counts a pass's units at the kind's pressed share, on `nvme` at 400 MB a second and on `ebs` at \
         an eighth of the stated bytes a second where that is more, and the walk of the slots beside them",
    );
    let full_table = new_volume(64 * GIB, 1_000_000, 1_024).expect("the owner plans");
    // By hand: 1,000,000 keys are 24,392 units at 30,518 ns and 840 ns each, 1.584395056 s a pass, and two of them fill
    // 16,387 blocks.
    assert_eq!(full_table.blocks.0, 5_171);
    let drive = NvmeBinding::of_kind("nvme");
    let large = (960 * GIB, 14_500_000, 1024, 1 << 34);
    let large = Sizing::on_kind(large.0, large.1, large.2, large.3, None, drive.as_ref());
    let large = large.expect("the larger owner plans");
    assert_eq!((large.delta_blocks, large.blocks.0), (262_147, 1_903));
    assert_eq!(products[1] * 10 / 145, 1_903, "the same by hand");
    page.states(
        "with no stated rate, 5,171 blocks a second for 1,000,000 keys on 64 GiB, and on `nvme` 1,903 for 14,500,000 keys \
         over 262,147 blocks. The wait for each unit command comes on top, so a device can carry less.",
    );
    page.states(
        "At 20,000,000 keys that edge is some 1,400 blocks a second on `nvme`, where the plan counts 4,800 for a \
         drive at its rate.",
    );
    assert_eq!(
        [255, 256].map(|keys| sized(GIB, keys, 4096).delta_blocks >= SUFFIX_REGION),
        [false, true]
    );
    page.states(&format!(
        "In a region of fewer than {} blocks, which a table of up to 255 objects has, a pass behind the first one that \
         the tenure timed is due by the blocks it lets in and the margin, and begins fewer passes than that half would.",
        grouped(SUFFIX_REGION)
    ));
    page.states(&format!(
        "A roll that finds no checkpoint of its tenure within half the delta blocks of the journal's head, {} \
         of a region of {}, runs the pass itself",
        grouped(delta / 2),
        grouped(delta)
    ));

    page.states(&format!("an entry of {ENTRY_LEN} bytes (`ENTRY_LEN`"));
    page.states(&format!("`B x C_page / {ENTRY_LEN}`"));
    let pages = (1..=u16::MAX).filter_map(NonZeroU16::new);
    let pages = pages.take_while(|pages| fence_fits(*pages)).count();
    page.states(&format!(
        "refuses a `B` above {}, the most pages whose fence pass the rule holds inside {} s",
        grouped(pages as u64),
        FENCE_SPAN_US / 1_000_000
    ));
    let (ceiling, pages) = (coverage_ceiling(), pages as u64);
    let beside = "pkvervalwid".len() + 11 + 16;
    let first = Key::Page(Shard::new(1).unwrap(), 0);
    let table = ITEM_LIMIT - beside - text(&first).len();
    let full = ((table - page_len(0)) / ENTRY_LEN) as u64;
    page.states(&format!(
        "commits a page of at most {} bytes less {beside} and the length of its key `page#<shard>#<page>`, \
         {} bytes at the most, so a page holds at most {} entries",
        grouped(ITEM_LIMIT as u64),
        grouped(table as u64),
        grouped(full)
    ));
    page.states(&format!(
        "`B` pages take at most `B x {}` entries, and the next bound is the lower one only from {} pages on",
        grouped(full),
        ceiling / full + 1
    ));
    assert!((ceiling / full) * full <= ceiling && (ceiling / full + 1) * full > ceiling);
    page.states(&format!(
        "refuses pages that take more than {} entries",
        grouped(ceiling)
    ));
    page.states(&format!(
        "`(C_page - {}) / {ENTRY_LEN}` rounded down, stays at or under it, so {} pages hold at most {} \
         entries each",
        page_len(0),
        grouped(pages),
        grouped(ceiling / pages)
    ));
    assert!(pages * (ceiling / pages + 1) > ceiling);
    let room = (1..=pages).map(|count| count * full.min(ceiling / count));
    let room = room.max().expect("a page count");
    page.states(&format!(
        "Under the production class a page takes at most {}, the most that the store's item holds, so the \
         largest room that the three bounds leave is {} entries.",
        grouped(full),
        grouped(room)
    ));
    page.states(&format!(
        "A key takes one entry, and up to {INTERVALS} where its intervals lie apart (`INTERVALS`"
    ));
    page.states(&format!(
        "In about one count in 1,000 of evenly spread keys of one entry each, the first page is full ahead of \
         0.95 of the room on {} pages of {} entries, ahead of 0.88 on {} pages of {} and ahead of 0.56 on {} \
         pages of 85.",
        ceiling / full,
        grouped(full),
        grouped(pages),
        grouped(ceiling / pages),
        grouped(pages)
    ));
    page.states(
        "three quarters of the room, on pages of 426 entries or more for each entry that a key takes.",
    );
    let brought = |call_ms: u64| grouped(AT_ONCE as u64 * 1000 / call_ms);
    page.states(&format!(
        "While a store call brings {AT_ONCE} keys or fewer, up to {} purges a second at a call of 10 ms and {} at \
         one of 20 ms, the page count costs a purge nothing.",
        brought(10),
        brought(20)
    ));
    let rounds = [430_usize, 2_400].map(|pages| pages.div_ceil(AT_ONCE));
    page.states(&format!(
        "up to the round of `B / 16` store calls that [a purge the owner \
         declines](agents/hosted-client.md#a-purge-the-owner-declines) states, {} calls for 430 pages and {} for 2,400.",
        rounds[0], rounds[1]
    ));
    page.states(
        "At `D` new entries a second on one shard, one for each invalidation of a new key and one for each \
         interval that lies apart from the key's others, three quarters of a room of `R` entries are used in \
         `3 x R / (4 x D)` seconds.",
    );
    page.states(&format!(
        "A key counts once for the shard's whole life, however often it is deleted, where the versions that \
         its deletes name meet. Where they lie apart it counts once for each run of versions that meet, up to \
         {INTERVALS}."
    ));
    let (held, changes, owners) = (3 * room / 4, 5_000_u64, 28_u64);
    let lasts = |one_in: u64| held * one_in * owners / changes;
    let (tenths, days) = ((lasts(2) + 180) / 360, (lasts(100) + 43_200) / 86_400);
    page.states(&format!(
        "a service of {} changes a second over {owners} owners, half of them deletes of distinct keys, sends \
         each owner {} such deletes a second, and three quarters of the largest room, {} entries, are used in \
         about {}.{} hours; at one delete in a hundred of the same changes they are used in about {days} days",
        grouped(changes),
        changes / 2 / owners,
        grouped(held),
        tenths / 10,
        tenths % 10
    ));
    page.states(&format!(
        "a page write costs one write unit for each started {} bytes of its item, and a page read one read unit \
         for each started {}",
        grouped(1024),
        grouped(4096)
    ));
    page.states(&format!(
        "so an owner starts once for each region of blocks that its changes fill: {} blocks of a region of {}",
        grouped(tenure),
        grouped(delta)
    ));
    page.states("`B` page writes of the pages' size for each region.");
    let starts = 86_400 * 6 / tenure;
    page.states(&format!(
        "At 6 blocks a second, which is 3 changes of a cached key a second where the removal and the refill take a \
         block each, a tenure lasts {tenure_s} s and a day holds {starts} starts."
    ));
    page.states(&format!("at {starts} starts a day:"));
    let units = |pages: u16, entries: usize, unit: usize| -> u64 {
        let item =
            |at| page_len(entries) + beside + text(&Key::Page(Shard::new(1).unwrap(), at)).len();
        (0..pages).map(|at| item(at).div_ceil(unit) as u64).sum()
    };
    let tenths = |value: u64, unit: u64| {
        let tenths = (value * 10 + unit / 2) / unit;
        format!("{}.{}", tenths / 10, tenths % 10)
    };
    let hundredths = |value: u64, unit: u64| {
        let hundredths = (value * 100 + unit / 2) / unit;
        format!("{}.{:02}", hundredths / 100, hundredths % 100)
    };
    let row = |pages: u16, entries: usize| {
        let count = u64::from(pages) * entries as u64;
        let bytes = u64::from(pages) * page_len(entries) as u64;
        (
            count,
            bytes,
            units(pages, entries, 1024),
            units(pages, entries, 4096),
        )
    };
    let (million, giga) = (1_000_000_u64, 1_000_000_000_u64);
    let (count, bytes, writes, _) = row(430, 233);
    page.states(&format!(
        "430 pages of 233 entries, {} entries: {} MB and {} write units a start, {} GB and {} million write \
         units a day.",
        grouped(count),
        tenths(bytes, million),
        grouped(writes),
        hundredths(bytes * starts, giga),
        hundredths(writes * starts, million)
    ));
    let (count, bytes, writes, _) = row(430, 2_326);
    page.states(&format!(
        "430 pages of 2,326 entries, {} entries: {} MB and {} write units a start, {} GB and {} million write \
         units a day.",
        grouped(count),
        tenths(bytes, million),
        grouped(writes),
        tenths(bytes * starts, giga),
        tenths(writes * starts, million)
    ));
    let (count, bytes, writes, reads) = row(430, 6_401);
    page.states(&format!(
        "430 pages of 6,401 entries, {} entries: {} MB, {} write units and {} read units a start, {} GB and {} \
         million write units a day.",
        grouped(count),
        tenths(bytes, million),
        grouped(writes),
        grouped(reads),
        tenths(bytes * starts, giga),
        tenths(writes * starts, million)
    ));
    let commit = units(1, 6_401, 1024);
    page.states(&format!(
        "An entry of the third row costs {} write units for each day it stands. Its commit, alone in a page \
         write, costs the {commit} units of its page once, so the starts pass the commit's price after {} days.",
        tenths(writes * starts, count),
        commit * count / (writes * starts)
    ));
    let (count, bytes, writes, _) = row(1024, 2_688);
    page.states(&format!(
        "1,024 pages of 2,688 entries, {} entries: {} MB and {} write units a start, {} GB and {} million write \
         units a day.",
        grouped(count),
        tenths(bytes, million),
        grouped(writes),
        tenths(bytes * starts, giga),
        tenths(writes * starts, million)
    ));
    let most = 86_400 / least_s;
    let a_day = |blocks_a_second: u64| 86_400 * blocks_a_second / tenure;
    page.states(&format!(
        "The starts follow the blocks: {} a day at 1 block a second, {} at 10, {} at 54 and {} at 100, and up to \
         {} times a day on a shard of shared reach with no standby named, {} times these figures.",
        a_day(1),
        a_day(10),
        a_day(54),
        a_day(100),
        grouped(most),
        (most + starts / 2) / starts
    ));
    page.states(&format!(
        "wherever fewer than `B` of a tenure's {} blocks each take a page write: 1 block in {} on 430 pages and 1 \
         in {} on 1,024.",
        grouped(tenure),
        (tenure + 215) / 430,
        (tenure + 512) / 1024
    ));
    page.states(&format!(
        "at most 208 bytes an entry by the sizes of those types, {} bytes at the ceiling",
        grouped(208 * ceiling)
    ));

    page.states(&format!(
        "The loop admits {ATTACH_STARTS_PER_WINDOW} new attach starts in {} s, and a shard that has no \
         standby for {} s",
        ATTACH_WINDOW_US / 1_000_000,
        STANDBY_TARGET_US / 1_000_000
    ));
    let zone = zone_tests::bounds();
    let seconds = |us: u64| us / 1_000_000;
    let timers = zone.config();
    let (period, tick) = (seconds(timers.report_period_us), seconds(timers.tick_us));
    let settle = seconds(timers.detach_settle_us);
    let marks = 2 * settle + 2 * tick;
    page.states(&format!(
        "The loop marks the owner's entry two settle times and two ticks behind the detach, {marks} s at a \
         `detach_settle_us` of {settle} s and a `tick_us` of {tick} s"
    ));
    page.states(&format!(
        "So at those values and a report period of {period} s the mark stands {} to {} s behind the \
         detector's reading.",
        tick + marks,
        period + 2 * tick + marks
    ));
    page.states(
        "While the listing keeps the instance, no mark comes, and a person first finds out why ([RB-retirement step \
         F1](runbooks/failover/RB-retirement.md#step-f1-find-what-stops-the-fence)).",
    );
    page.states(&format!(
        "The page `shard-unserved` counts a shard that nobody serves to {} s at that configuration",
        grouped(seconds(zone.unserved_us()))
    ));
    page.states(&format!(
        "{REPLACEMENTS_INFLIGHT_MAX} replacement at a time in the zone"
    ));
    let (small, large) = (sized(4 * GIB, 1024, 4096), sized(64 * GIB, 1024, 253_888));
    assert_eq!(small.layout, large.layout);
    assert_ne!(small.layout, sized(4 * GIB, 1025, 4096).layout);
    page.states("The new volume takes the shard's `layout` of the directory file");
    page.states(
        "An owner refuses a volume whose layout differs from its plan's, so change the two together. \
         Shards of one zone may differ.",
    );
    let spare = u64::from(example.layout.entries) - most_keys(64 * GIB, 20_000);
    page.states(&format!(
        "its `entries` are `keys_max` and {spare} more, and the slots of its removals stand among them. **One rule \
         gives the objects that rest where the slots bind: the `entries`, less the slots that maintenance keeps \
         free.** Those are the slots above `keys_max`, or where that is more, the device kind's share of `keys_max` \
         and {spare} with the slots that removals hold on top"
    ));
    assert_eq!(spare, 64);
    let above = |keys: u64| u64::from(sized(64 * GIB, keys, 1024).layout.entries) - keys - spare;
    let whole = 112_192;
    assert_eq!(
        (above(1_024), above(4_096), above(whole - 1), above(whole)),
        (68, 260, 7_015, 7_016)
    );
    assert_eq!(above(1_000_000), above(whole));
    page.states(&format!(
        "The layout's `entries` are `keys_max`, {spare} more and, above those, {} at 1,024 keys, {} at 4,096 \
         and {} from {} keys on: one slot for each 16 of the first two",
        above(1_024),
        above(4_096),
        grouped(above(whole)),
        grouped(whole)
    ));
    let rested = sized(64 * GIB, 4_096, 1024).rest;
    assert_eq!(rested, 4_096);
    page.states(&format!(
        "Those slots and the {spare} stay free, so a full cache of 4,096 keys rests {} objects.",
        grouped(rested)
    ));
    page.states(
        "so more of them rest, up to the slots the floor leaves. Each count is the rule's upper bound",
    );

    let wanted = 200_000_000_u64;
    let resting = ebs_start_rests(64 * GIB, 20_000, None);
    let owners = wanted.div_ceil(resting);
    let even = wanted.div_ceil(owners);
    assert!((resting - even) * 1_000 < 3 * even);
    page.states(&format!(
        "For {} objects of 20,000 bytes: the start of an owner over its mapped `ebs` volume of 64 GiB with no stated \
         rate rests {} of them, so the workload takes {owners} owners. An even share is {} objects, so each owner has \
         room for {} more, under 3 in 1,000 of skew.",
        grouped(wanted),
        grouped(resting),
        grouped(even),
        grouped(resting - even)
    ));
    let roles = 2 * owners;
    let hosts = roles.div_ceil(u64::from(HOST_ROLES_MAX));
    page.states(&format!(
        "That is {owners} volumes of 64 GiB and {roles} processes with a standby for each shard, on \
         {hosts} hosts or more at a `host_roles_max` of {HOST_ROLES_MAX}."
    ));
    let max = u64::from(HOST_ROLES_MAX);
    page.states(&format!(
        "{hosts} hosts leave {} roles free.",
        hosts * max - roles
    ));
    let role = example.budgets;
    let example_keys = most_keys(64 * GIB, 20_000);
    let example_plan = new_plan(&configured(64 * GIB, example_keys, 20_000, ENGINE_BYTES).unwrap());
    let example_arena = example_plan.dataplane().arena.validate();
    let example_backing = example_arena.expect("the arena validates").backing_len() as u64;
    page.states(&format!(
        "A host of {max} roles takes {} network interfaces, {} CPUs, {max} volume attachments, {} bytes \
         of memory and {} hugepages of 2 MiB",
        max + 1,
        max + 1,
        grouped(max * role),
        max * (example_backing / huge)
    ));
    let rated = Sizing::of(64 * GIB, example_keys, 20_000, ENGINE_BYTES, RATES);
    let rated = rated.expect("the rated sizing plans");
    let rated_rests = ebs_start_rests(64 * GIB, 20_000, RATES);
    page.states(&format!(
        "The start of such an owner over its mapped volume rests {} objects over its {} delta blocks, so the workload \
         takes {} of them.",
        grouped(rated_rests),
        grouped(rated.delta_blocks),
        wanted.div_ceil(rated_rests)
    ));
    let rated_config = Config {
        volume_iops: RATES.map(|(operations, _)| operations),
        volume_bytes_per_sec: RATES.map(|(_, bytes)| bytes),
        ..configured(64 * GIB, example_keys, 20_000, ENGINE_BYTES).unwrap()
    };
    let rated_plan = new_plan(&rated_config);
    let rated_arena = rated_plan.dataplane().arena.validate();
    let rated_backing = rated_arena.expect("the arena validates").backing_len() as u64;
    let (operations, bytes) = RATES.expect("the rated table's rates");
    let more = AttachShape::body_checkers(DeviceKind::Ebs, Some(operations), Some(bytes));
    page.states(&format!(
        "takes one CPU more if that thread is to run: {} CPUs for {max} such roles under one permitted set",
        max * (1 + more as u64) + 1
    ));
    let more = [
        "",
        ", and each owner a CPU more for the thread that checks its bodies",
    ][more];
    page.states(&format!(
        "Where the owners' files state 64,000 operations and 4,000,000,000 bytes a second, the {max} roles take \
         about {} MB of memory and {} hugepages{more} ([The delta region of a volume]\
         (#the-delta-region-of-a-volume)).",
        grouped(max * rated.budgets / 1_000_000),
        max * (rated_backing / huge)
    ));
    page.states("An owner's coverage stands beside both: at most 208 bytes for each entry of its shard's pages");
    page.states(&format!(
        "The coverage of {max} owners adds at most {} bytes where each shard's pages stand at the create's \
         ceiling.",
        grouped(max * 208 * ceiling)
    ));
    page.states(&format!(
        "from 100 to 256,000 and at most 1,000 for each GiB (`crates/kestrike-aws/src/ec2/actions.rs`), \
         so at most {} on 64 GiB",
        grouped(64 * 1_000)
    ));
    page.states(&format!(
        "At most {} client processes read the zone, {admitted} for each owner. A host that reads every \
         owner runs {owners} client processes, with {owners} network interfaces and {owners} polling \
         CPUs, and no more than {admitted} hosts do.",
        u64::from(admitted) * owners
    ));
    page.states(&format!(
        "so the first standbys of {owners} shards take at least {} such windows",
        owners.div_ceil(u64::from(ATTACH_STARTS_PER_WINDOW))
    ));
    page.states(&format!(
        "an owner of {} objects takes at least {} tenures over its {} delta blocks, and {} where each rolls {} blocks \
         ahead of the last",
        grouped(resting),
        grouped(resting.div_ceil(example.delta_blocks)),
        grouped(example.delta_blocks),
        grouped(resting.div_ceil(example.delta_blocks - margin)),
        grouped(margin)
    ));
    let four = 4 * ebs_start_rests(1024 * GIB, 20_000, None);
    page.states(&format!(
        "The starts of 4 owners over volumes of 1 TiB rest {} objects, under {} percent of the workload.",
        grouped(four),
        four * 100 / wanted + 1
    ));

    let pool = arena.pool(crate::storage::PoolKind::Maintenance);
    let reads_out = u64::from(pool.count);
    let nvme = crate::storage::AttachShape::expected_grant(crate::bind::DeviceKind::Nvme);
    let (long, short, unit) = (u64::from(pool.buffer_len), u64::from(nvme), IO_UNIT as u64);
    let recovery = plan.storage.volume().recovery;
    let share = recovery.io;
    let local = configured(64 * GIB, 1_024, 1_024, None).expect("the sizing configures");
    let part = mapped_plan(&local, DeviceKind::Nvme).recovery_share();
    // The pool holds a buffer for each of the 16 reads a warm load keeps outstanding at the most, and the plan
    // funds two windows of them, 24 output bytes for each input byte.
    let funded = recovery.output_bytes / 24 / pool.buffer_len as usize;
    assert_eq!(
        (pool.count, funded, share.interval, share.owners),
        (16, 2, 1_000_000, 1)
    );
    page.states(&format!(
        "in commands of the attach shape's length, {} bytes on an EBS volume and a rotating disk and {} \
         on an NVMe device, sixteen outstanding at the most",
        grouped(long),
        grouped(short)
    ));
    page.states(&format!(
        "The plan's recovery share of {} MiB a second is its one owner's, and these reads run outside a \
         share of one owner",
        share.bytes >> 20
    ));
    let read = |objects: u64| {
        let units = crate::failover::records::slot_units(objects);
        let ahead = long / unit - crate::failover::records::FIRST_SLOT_UNIT;
        (units * unit, 1 + (units - ahead).div_ceil(long / unit))
    };
    let most = u64::from(sized(volumes[0].0, keys[0], 4096).layout.entries);
    let ((small, few), (large, many)) = (read(131_072), read(most));
    assert_eq!((few, many), (51, 700));
    page.states(&format!(
        "so a checkpoint of 131,072 objects is {} bytes in {few} commands, and one of {} objects, about the \
         most under the absent `engine_bytes`, is {} bytes in {many} commands.",
        grouped(small),
        grouped(most),
        grouped(large)
    ));
    assert_eq!(
        (many * 1_000 / 16, many * 10_000 / 16, large / 1_000_000),
        (43_750, 437_500, 183)
    );
    page.states(&format!(
        "for the {many} commands 0.04 s where the device answers {} bytes in 1 ms, 0.44 s where it takes 10 ms, and \
         0.2 s at the least at 1,000,000,000 bytes a second.",
        grouped(long)
    ));
    assert_eq!(
        (
            large * 1_000 / part.bytes,
            16 * short * 100_000 / part.bytes
        ),
        (916, 1_048)
    );
    page.states(&format!(
        "A share that its host divides over more than one owner charges these reads. The plan divides one on `nvme` \
         alone, where an owner's part of {} bytes a second admits the {} bytes in 0.9 s. Sixteen commands keep up \
         with that part on a device that answers {} bytes inside 10.4 ms",
        grouped(part.bytes),
        grouped(large),
        grouped(short)
    ));
    let (journal, commands) = (delta * unit, (delta * unit).div_ceil(long));
    let (long_region, longest_commands) = (262_147 * unit, (262_147 * unit).div_ceil(long));
    page.states(&format!(
        "A restart behind a tenure that filled {} blocks reads them again, on an EBS volume in {commands} reads of \
         {} bytes, sixteen outstanding.",
        grouped(delta),
        grouped(long)
    ));
    page.states(&format!(
        "A region of {} delta blocks adds at most {} bytes in {commands} commands of the same kind, and one of \
         {} blocks {} in {}.",
        grouped(delta),
        grouped(journal),
        grouped(262_147),
        grouped(long_region),
        grouped(longest_commands)
    ));
    let ((eight, eight_commands), (twenty, twenty_commands)) = (read(8_000_000), read(20_000_000));
    let sixteen_ms = |commands: u64, answer_ms: u64| commands * answer_ms / 16;
    let times = [
        (eight_commands, 1),
        (eight_commands, 10),
        (twenty_commands, 1),
        (twenty_commands, 10),
    ];
    assert_eq!(
        times.map(|(commands, answer_ms)| sixteen_ms(commands, answer_ms)),
        [190, 1_905, 476, 4_764]
    );
    page.states(&format!(
        "one of 8,000,000 objects is {} bytes in {} commands, 0.2 s where the device answers a command in 1 \
         ms and 1.9 s where it takes 10 ms, and one of 20,000,000 objects is {} bytes in {} commands, 0.5 s \
         and 4.8 s. A volume of 1,000,000,000 bytes a second takes 0.8 s and 2.0 s at the least.",
        grouped(eight),
        grouped(eight_commands),
        grouped(twenty),
        grouped(twenty_commands)
    ));
    let slow = |objects: u64| sixteen_ms(read(objects).1 + longest_commands, 10) <= 60_000;
    page.states(&format!(
        "With the {} commands of the longest delta region, full, behind it, at 10 ms a command the two reads take \
         more than 60 seconds from {} objects on.",
        grouped(longest_commands),
        grouped(largest(slow, most, 1 << 32) + 1)
    ));
    // The delta region of a local volume: a new volume's plan on each local kind beside the plan by a record of
    // the region every volume held before.
    let local = |keys: u64, kind: DeviceKind, earlier: bool| {
        let config = configured(64 * GIB, keys, 1_024, None::<u64>).expect("the sizing configures");
        let mapped = crate::host::recover_reach_tests::mapped(kind);
        let plan = match earlier {
            true => {
                let recorded = sized(64 * GIB, keys, 1_024).layout;
                Plan::recorded(&config, CpuSet::empty(), Some(&mapped), &recorded)
            }
            false => Plan::of(&config, CpuSet::empty(), Some(&mapped)),
        };
        plan.expect("the sizing plans on a local device")
    };
    let blocks = |plan: &Plan| crate::failover::records::delta_blocks(&plan.layout());
    let (hdd, nvme) = (DeviceKind::Hdd, DeviceKind::Nvme);
    let (least, million) = (16_384, 1_000_000);
    let longer = blocks(&local(least, hdd, false));
    assert_eq!(
        [
            blocks(&local(least - 1, hdd, false)),
            blocks(&local(least, nvme, false)),
            blocks(&local(million, nvme, false)),
            blocks(&local(least, hdd, true)),
            blocks(&local(least, nvme, true)),
            blocks(&local(million, nvme, true)),
        ],
        [longer - 4, longer, 262_147, delta, delta, delta],
        "the region of each local kind, new and by the record"
    );
    assert_eq!(
        local(4_096, hdd, false).layout(),
        local(4_096, hdd, true).layout()
    );
    assert_ne!(
        local(4_097, hdd, false).layout(),
        local(4_097, hdd, true).layout()
    );
    let line = |keys: u64, kind: DeviceKind| {
        let entry = NvmeBinding::of_kind(kind.name());
        let sizing = Sizing::on_kind(64 * GIB, keys, 1_024, 4 * GIB, None, entry.as_ref());
        let sizing = sizing.expect("the sizing plans");
        (sizing.layout, sizing.delta_blocks)
    };
    for (keys, printed, [on_nvme, on_hdd]) in [
        (60, 259, [259, 259]),
        (100, 403, [403, 403]),
        (4_096, 16_387, [16_387, 16_387]),
        (4_097, 16_387, [16_391, 16_391]),
        (16_383, 16_387, [65_535, 65_535]),
        (16_384, 16_387, [65_539, 65_539]),
        (335_831, 16_387, [65_539, 65_539]),
        (335_832, 16_387, [262_147, 65_539]),
        (million, 16_387, [262_147, 65_539]),
        (1_566_915, 65_539, [262_147, 65_539]),
    ] {
        for (kind, region) in [(DeviceKind::Ebs, printed), (nvme, on_nvme), (hdd, on_hdd)] {
            let started = mapped_plan(&configured(64 * GIB, keys, 1_024, 4 * GIB).unwrap(), kind);
            assert_eq!(
                line(keys, kind),
                (started.layout(), region),
                "{keys} keys on {kind}"
            );
        }
    }
    assert_eq!(
        [DeviceKind::Ebs, nvme, hdd].map(|kind| line(million, kind).0.units),
        [114_652, 360_412, 163_804]
    );
    let sentence = "For 1,000,000 keys of 1,024 bytes on 64 GiB the line gives 114,652 units with 16,387 delta \
        blocks for `ebs`, 360,412 with 262,147 for `nvme` and 163,804 with 65,539 for `hdd`.";
    assert!(
        guide.contains(sentence),
        "the reconciler's guide states: {sentence}"
    );
    page.states(
        "A new volume lays out four delta blocks a key, at least 256, up to 16,384, 65,536 or 262,144 blocks: 16,387, \
         65,539 or 262,147 with the three by which the root's unit rounds its prefix up. On the kinds `nvme` and \
         `hdd` the limit is 65,536 at the least, and on `ebs` 16,384. The figures of this page that name 16,387 \
         delta blocks are those of an EBS volume.",
    );
    page.states(
        "it reads the layout of its volume's record ahead of its plan and plans the region that layout states. On \
         every kind it plans a record of each of the three limits, and one of 1,048,576 blocks, which it gives to no new \
         volume.",
    );
    let earlier_keys = |keys: u64, kind: DeviceKind| {
        let record = local(keys, kind, false).layout();
        let named = u64::from(record.entries) - 64;
        let config =
            configured(64 * GIB, named, 1_024, ENGINE_BYTES).expect("the sizing configures");
        let laid = |most| Plan::laid(&config, super::super::Form { most, top: false });
        let limits = [16_384, 65_536];
        limits
            .iter()
            .any(|most| laid(*most) == Some(record))
            .then_some(named)
    };
    for kind in [nvme, hdd] {
        assert_eq!(
            [57, 58, 4_095, 4_096, 4_097, 16_383, 16_384].map(|keys| earlier_keys(keys, kind)),
            [Some(64), None, None, Some(4_356), None, None, Some(17_412)]
        );
    }
    assert_eq!(
        [57, 58, 4_095, 4_096, 4_097].map(|keys| earlier_keys(keys, DeviceKind::Ebs)),
        [Some(64), None, None, Some(4_356), Some(4_357)]
    );
    page.states(
        "Its words name a `keys_max` of the record's entries less 64 where the record's delta region stands at a \
         limit that build admits: on `nvme` and `hdd` at 4,096 keys and from 16,384 on, and on `ebs` from 4,096 on.",
    );
    page.states(
        "At the other counts of 58 keys or more its words say that no `keys_max` plans the record",
    );
    let prefix = |earlier: bool| local(million, hdd, earlier).layout().units * unit;
    let charged = |kind, earlier| on_aarch64(local(million, kind, earlier).allowance()) as u64;
    page.states(&format!(
        "The longer region adds {} bytes to the prefix, and a warm start is charged for what the records of a \
         full region can leave standing: for an owner of {} keys of 1,024 bytes on 64 GiB a start's allowance is {} bytes \
         at the most on `hdd` over {} blocks where {} take {}, and on `nvme` over {} blocks {} where they take {}.",
        grouped(prefix(false) - prefix(true)),
        grouped(million),
        grouped(charged(hdd, false)),
        grouped(longer),
        grouped(delta),
        grouped(charged(hdd, true)),
        grouped(262_147),
        grouped(charged(nvme, false)),
        grouped(charged(nvme, true))
    ));
    let sum = |kind, earlier| local(least, kind, earlier).budgets();
    page.states(&format!(
        "The three budgets of an owner of {} such keys sum to {} bytes on `hdd` and {} on `nvme`, where {} on \
         `hdd` and {} on `nvme` held a region of {} blocks.",
        grouped(least),
        grouped(sum(hdd, false)),
        grouped(sum(nvme, false)),
        grouped(sum(hdd, true)),
        grouped(sum(nvme, true)),
        grouped(delta)
    ));
    let region = longer * unit;
    let reads = |blocks: u64| [long, short].map(|command| (blocks * unit).div_ceil(command));
    let [rotating, drive] = reads(longer);
    page.states(&format!(
        "A restart behind a tenure that filled the longer region reads {} bytes of delta blocks, in {} commands of \
         {} bytes on `hdd` and {} of {} on `nvme`, sixteen outstanding.",
        grouped(region),
        grouped(rotating),
        grouped(long),
        grouped(drive),
        grouped(short)
    ));
    let slow = |objects: u64| sixteen_ms(read(objects).1 + rotating, 10) <= 60_000;
    page.states(&format!(
        "With the {} commands behind the checkpoint's, at 10 ms a command the two reads take more than 60 \
         seconds from {} objects on.",
        grouped(rotating),
        grouped(largest(slow, most, 1 << 32) + 1)
    ));
    let (on_disk, on_drive) = (9, 16);
    page.states(&format!(
        "A first open reads the whole region twice ahead of its two roots: {} commands on `hdd`, up to {on_disk} at the \
         device at once, and {} on `nvme`, up to {on_drive}.",
        grouped(2 * rotating),
        grouped(2 * drive)
    ));
    page.states(&format!(
        "Over a region whose every unit holds such a block the first start sends {} commands on `hdd` and {} on \
         `nvme`, {} bytes, and the second {} and {}.",
        grouped(3 * rotating),
        grouped(3 * drive),
        grouped(3 * region),
        grouped(2 * rotating),
        grouped(2 * drive)
    ));
    // Each reading and the zeroing wait for their own last command: the waits times the answer time, in milliseconds.
    let waits = [rotating.div_ceil(on_disk), drive.div_ceil(on_drive)];
    assert_eq!(
        waits.map(|waits| [2 * waits, 3 * waits]),
        [[228, 342], [258, 387]]
    );
    page.states(
        "Where the device answers a command in 1 ms, the open over a region with no such block takes 0.23 s on \
         `hdd` and 0.26 s on `nvme`, and the start that zeroes 0.34 s and 0.39 s; at 10 ms a command they take 2.3 \
         s and 2.6 s, and 3.4 s and 3.9 s.",
    );
    let longest = reads(262_147)[1];
    let waits = [2, 3].map(|times| times * longest.div_ceil(on_drive));
    assert_eq!((longest, waits), (8_193, [1_026, 1_539]));
    page.states(
        "An `nvme` region of 262,147 blocks is 8,193 commands for each reading: the open takes 1.0 s and the start \
         that zeroes 1.5 s at 1 ms a command, and 10.3 s and 15.4 s at 10 ms.",
    );
    let longest = reads(262_147)[0];
    let waits = [2, 3].map(|times| times * longest.div_ceil(on_disk));
    assert_eq!((longest, waits), (4_097, [912, 1_368]));
    page.states("On `hdd` it is 4,097: 0.9 s and 1.4 s, and 9.1 s and 13.7 s.");
    page.states(&format!(
        "While the device answers the bootstrap's commands the owner renews its status each second, for {} s \
         from its start, and the agent reads a process silent {} s behind its last status.",
        crate::host::agent::PROGRESS_US / 1_000_000,
        crate::host::agent::RESTART_GRACE_US / 1_000_000
    ));
    page.states(&format!(
        "A build from before the kinds' regions lays out at most {} delta blocks on every kind. Over a volume that \
         holds more, its start ends as a fault at the vetting of the volume record, ahead of every write, and its \
         words say that no `keys_max` plans the recorded layout and that its delta region holds {longer} blocks, \
         or four a key and three more under {} keys. A zone goes back to such a build with its `ebs` volumes of \
         {} blocks or fewer and \
         with each local volume of {} keys or fewer as they are",
        grouped(delta - 3),
        grouped(least),
        grouped(delta),
        grouped((delta - 3) / 4)
    ));
    page.states(
        "nine tenths of the stated operations and at most 3,300 commands a second, of 16 blocks each where both \
         rates are stated and of one block where either is left out",
    );
    page.states(
        "On `hdd`, at 5,818 blocks a second: fills of one unit at the 500 MiB a second of a large `st1` volume, 22 of \
         them to a block.",
    );
    page.states(
        "A pass is counted at the kind's pressed share, on `ebs` at an eighth of the stated bytes a second where \
         that is more, and at 840 nanoseconds an object beside its units, 4,250 on `nvme`. On `nvme` that count takes \
         400 MB a second, where a pressed pass goes faster.",
    );
    page.states(
        "So 65,536 blocks ask 44,739,243 stated bytes a second and 262,144 ask 178,956,971, which an `st1` volume \
         sustains from 4,370 GiB on. On a volume of 64 GiB, and of 12,800 GiB in the last row:",
    );
    page.states("On a simulated volume of 15 GiB that stated 16,000 operations the passes filled that region, and PUTs waited until they ended.");
    let permille = |region: u64| 1_000 * read(900_000).0 / (region / 2 * unit);
    assert_eq!([65_536, 262_144].map(permille), [669, 167]);
    assert_eq!(read(900_000).0.div_ceil(1_000_000), 90);
    page.states(
        "At 900,000 keys a pass writes 90 MB: 67 bytes for each 100 of the log over 65,536 blocks, and 17 over 262,144.",
    );
    page.states(
        "On `nvme` and on `hdd` a new volume also takes the next limit while one pass writes more than a quarter of the \
         log that half of the region holds.",
    );
    page.states("at 83,886,080 a second on `ebs` where none are stated");
    page.states(
        "on `hdd` at the 40 MiB a second that an `st1` volume sustains for each TiB, 500 MiB at the most.",
    );
    let ebs = DeviceKind::Ebs;
    let rules = [
        (
            ebs,
            (Some(16_000), Some(1_000_000_000)),
            64,
            Some(97_909),
            Some(391_686),
        ),
        (
            ebs,
            (Some(3_000), Some(125_000_000)),
            64,
            Some(188_238),
            None,
        ),
        (ebs, (None, None), 64, Some(1_566_915), None),
        (ebs, (Some(3_000), None), 64, Some(1_915_122), None),
        (nvme, (None, None), 64, Some(16_384), Some(335_832)),
        (hdd, (None, None), 64, Some(16_384), None),
        (hdd, (None, None), 4_369, Some(16_384), None),
        (hdd, (None, None), 4_370, Some(16_384), Some(335_832)),
        (hdd, (None, None), 12_800, Some(16_384), Some(335_832)),
    ];
    for (kind, (volume_iops, volume_bytes_per_sec), gib, long, longest) in rules {
        let entry = crate::host::recover_reach_tests::mapped(kind);
        let asked = |keys: u64, volume: u64| {
            let config = configured(volume, keys, 1_024, 4 * GIB).unwrap();
            let config = Config {
                volume_iops,
                volume_bytes_per_sec,
                ..config
            };
            let asked = super::super::AskedRegion::of(&config, Some(&entry));
            asked.region.min(4 * keys)
        };
        for (from, region) in [(long, 65_536), (longest, 262_144)] {
            let from = from.unwrap_or(1 << 32);
            let found = [from - 1, from].map(|keys| asked(keys, gib * GIB) >= region);
            let reached = from < 1 << 32;
            assert_eq!(
                found,
                [false, reached],
                "{kind} {volume_iops:?} of {gib} GiB: {region} blocks"
            );
        }
    }
    for row in [
        "| `ebs`, 16,000 operations and 1,000,000,000 bytes | 52,800 | 97,909 keys | 391,686 keys |",
        "| `ebs`, 3,000 operations and 125,000,000 bytes | 27,465 | 188,238 keys | none |",
        "| `ebs`, no rate stated | 3,300 | 1,566,915 keys | none |",
        "| `nvme` | 4,800 | 16,384 keys | 335,832 keys |",
        "| `hdd` | 5,818 | 16,384 keys | none |",
        "| `hdd`, 12,800 GiB | 5,818 | 16,384 keys | 335,832 keys |",
    ] {
        page.states(row);
    }
    let carried = |keys: u64, most: u64| {
        let config = Config {
            volume_iops: Some(256_000),
            volume_bytes_per_sec: Some(4_194_304_000),
            ..configured(64 * GIB, keys, 1_000, 8 * GIB).unwrap()
        };
        let form = super::super::Form { most, top: true };
        let plan = Plan::regioned(&config, CpuSet::empty(), None, form);
        plan.expect("the sizing plans").region_blocks_a_second()
    };
    // By hand: a pass writes one unit of 15,625 ns for each 41 keys and one more, and takes 840 ns a key beside them.
    for (keys, long, longest) in [
        (1_000_000, 26_835, 107_338),
        (4_000_000, 6_709, 26_835),
        (12_000_000, 2_236, 8_945),
        (14_500_000, 1_850, 7_402),
        (15_000_000, 1_789, 7_156),
    ] {
        let found = [65_536, 262_144].map(|most| carried(keys, most));
        assert_eq!(found, [long, longest], "{keys} keys");
        page.states(&format!(
            "| {} | {} | {} |",
            grouped(keys),
            grouped(long),
            grouped(longest)
        ));
    }
    for (last, most) in [(3_676_157, 65_536), (14_704_195, 262_144)] {
        let found = [last, last + 1].map(|keys| carried(keys, most) >= 7_300);
        assert_eq!(found, [true, false], "{most} blocks end at {last} keys");
    }
    let sealed = |kind, rates| crate::storage::AttachShape::sealed_blocks(kind, rates);
    assert_eq!(
        [
            sealed(ebs, (Some(256_000), Some(4_194_304_000))),
            sealed(ebs, (None, None)),
            sealed(nvme, (None, None)),
            sealed(hdd, (None, None)),
        ],
        [7_300, 3_300, 4_800, 5_818]
    );
    page.states(
        "The plan takes 7,300 blocks a second as the most that one owner's thread seals. The \
         start's line holds a region to that estimate, or to the journal's rate of the volume where that is less: 3,300 on `ebs` with no rate stated, 4,800 on `nvme` and \
         5,818 on `hdd`. So 262,147 blocks carry the thread's limit up to 14,704,195 keys on the volume above, and \
         65,539 blocks up to 3,676,157.",
    );
    // By hand: a pass there takes 20,480 ns for each 41 keys and once more, and 4,250 ns a key beside them.
    let on_drive = |keys: u64| {
        let config = configured(64 * GIB, keys, 1_024, 8 * GIB).unwrap();
        let entry = crate::host::recover_reach_tests::mapped(nvme);
        let form = super::super::Form {
            most: 262_144,
            top: true,
        };
        let plan = Plan::regioned(&config, CpuSet::empty(), Some(&entry), form);
        plan.expect("the sizing plans").region_blocks_a_second()
    };
    assert_eq!(
        [5_749_423, 5_749_424, 14_500_000].map(on_drive),
        [4_800, 4_799, 1_903]
    );
    page.states("On `nvme` 262,147 blocks carry its 4,800 up to 5,749,423 keys.");
    let stated = Some((256_000, 4_194_304_000));
    let past = Sizing::of(60 * GIB, 12_000_000, 1_000, 8 * GIB, stated).expect("the owner plans");
    page.states(&format!(
        "An `ebs` owner of 12,000,000 keys of 1,000 bytes on 60 GiB, with an `engine_bytes` of 8 GiB and a file that \
         states 256,000 operations and 4,194,304,000 bytes a second, holds {} objects. While its PUTs seal all the \
         blocks that it can, it carries {}.",
        grouped(past.rest),
        grouped(past.carried)
    ));
    page.states(
        "A region of 65,539 blocks bears the thread's rate over few objects, up to the 3,676,157 above. Over many, as \
         the 12,000,000 of the table, an owner that seals at that rate starts one pass almost directly behind another",
    );
    page.states(
        "In simulation owners of 12,000,000 objects were offered nine tenths of 7,300 blocks a second for ten minutes. \
         Over 262,147 blocks no fill was refused.",
    );
    let (pressed, slot_ns) = (
        super::super::unit_ns(crate::storage::AttachShape::pass_share(ebs).1),
        crate::storage::AttachShape::pass_slot_ns(ebs),
    );
    assert_eq!(slot_ns, 840);
    let measured = u128::from(super::super::pass_ns(1_530_000, pressed, slot_ns));
    let carried = u128::from(delta) * 1_000_000_000 / (2 * measured);
    page.states(&format!(
        "two passes over 1.53 million objects fill {} blocks at {} blocks a second.",
        grouped(delta),
        grouped(((carried + 5) / 10 * 10) as u64)
    ));
    let same = new_volume(64 * GIB, 1_530_000, 1_024).expect("the owner plans");
    assert_eq!(same.delta_blocks, delta);
    assert_eq!(
        u128::from(same.blocks.0),
        carried,
        "the command counts as the start"
    );
    page.states(&format!(
        "By the start's count for a volume that states no rate, which takes in the walk of the slots, two \
         passes over 1.53 million objects fill {} blocks at {} a second",
        grouped(delta),
        grouped(((carried + 5) / 10 * 10) as u64)
    ));
    page.states("The line `journal` of `kestrike-inspect plan` counts by the same rule");
    page.states(
        "On an `io2` volume an owner of 12,000,000 keys was live again later behind a clean stop over 262,147 blocks \
         than over 65,539, and it took more evicting fills a second over the longer region.",
    );
    let start = [262_147, 65_539].map(|blocks: u64| read(12_000_000).0 + blocks * unit);
    assert_eq!(
        [
            start[0] / 4_000_000,
            start[0] / 500_000,
            start[1] / 125_000,
            start[1] / 500_000
        ],
        [568, 4_545, 11_738, 2_934]
    );
    page.states(&format!(
        "A start of 12,000,000 keys reads {} bytes behind a full region of 262,147 blocks, 0.6 s at 4,000,000,000 \
         bytes a second and 4.5 s at the 500,000,000 of a large `st1` volume. It reads {} behind 65,539 blocks: 11.7 s \
         at 125,000,000 bytes a second and 2.9 s at 500,000,000.",
        grouped(start[0]),
        grouped(start[1])
    ));
    page.states(
        "The rows below are of a simulated owner over 64 GiB that states 256,000 operations and 4,000,000,000 bytes. Its \
         load, 108,000 fills a second for a minute, is an input: the count of fills of 4,096 bytes for which the plan \
         keeps free slots.",
    );
    page.states(
        "| 1,000,000 | 16,387 | none | | 1,000,000 | 262,147 | none | | 4,000,000 | 65,539 | none | | 4,000,000 | \
         262,147 | none | | 12,000,000 | 65,539 | a part of them | | 12,000,000 | 262,147 | none |",
    );
    page.states(
        "`host::plan::tests::spread::an_owner_on_a_new_rotating_volume_of_12_800_gib_takes_125_000_small_fills_a_second_over_3_000_000_objects_and_refuses_none` \
         ran over 3,000,000 objects: for a minute the journal took the records of 125,000 fills of one unit a second and \
         refused none.",
    );
    let asked = [262_144, 65_536].map(|most| {
        let config = configured(12_800 * GIB, 8_700_000, 1_024, 8 * GIB).unwrap();
        let entry = crate::host::recover_reach_tests::mapped(hdd);
        let form = super::super::Form { most, top: true };
        let plan = Plan::regioned(&config, CpuSet::empty(), Some(&entry), form);
        let plan = plan.expect("the sizing plans");
        let allowance = on_aarch64(plan.allowance()) as u64;
        (allowance, allowance + 8 * GIB + plan.headroom() as u64)
    });
    page.states(&format!(
        "On 12,800 GiB with objects of 1,024 bytes and an `engine_bytes` of 8,589,934,592, the allowance of a start of \
         8,700,000 keys is {} bytes over 262,147 blocks and {} over 65,539. With the engine's bytes and the headroom \
         of a capture pass that start asks its host for {} bytes over the longer region.",
        grouped(asked[0].0),
        grouped(asked[1].0),
        grouped(asked[0].1)
    ));
    page.states(
        "How long it takes behind a full region is not known: no rotating volume was started so. The bytes of the \
         checkpoint and of the region over the volume's bytes a second are the least time that the reading takes",
    );
    assert_eq!(
        (262_147 * unit).div_ceil(12_500_000),
        86,
        "tenths of a second"
    );
    page.states(
        "a host that carries 125,000,000 bytes a second to its volume reads the 1,073,754,112 bytes of the region in \
         8.6 s.",
    );
    page.states("A second restart can find more than that, and at the worst all of the region.");
    let sent = |blocks: u64| (blocks * unit).div_ceil(long);
    let longest = 262_147;
    let left = longest / 2 * 2 - longest / 4;
    assert_eq!(
        [longest, left].map(|blocks| [1, 10].map(|ms| sixteen_ms(sent(blocks), ms))),
        [[256, 2_560], [192, 1_920]]
    );
    page.states(&format!(
        "Of {} blocks that is {} bytes in {} commands of {} bytes: 0.3 s where the device answers a command in 1 \
         ms and 2.6 s where it takes 10 ms, sixteen at a time, and 1.0 s at the least on a volume of 1,048,576,000 \
         bytes a second. A planned restart leaves at most its reach of them ([A larger owner](#a-larger-owner)): where \
         a pass lets in a quarter of the region or more that is {} blocks in {} commands, 0.2 s and 1.9 s. No new volume takes \
         {} blocks. At 125,000,000 bytes a second a start behind a crash reads such a region once at the most, in \
         34.4 s, and a first open reads it twice.",
        grouped(longest),
        grouped(longest * unit),
        grouped(sent(longest)),
        grouped(long),
        grouped(left),
        grouped(sent(left)),
        grouped(1_048_576)
    ));
    assert_eq!(
        [
            2 * 65_539 * unit * 10 / 125_000_000,
            2 * 65_539 * unit * 10 / (4_000 * 262_144),
            longest * unit * 10 / (4_000 * 262_144)
        ],
        [42, 5, 10],
        "tenths of a second, rounded down"
    );
    assert_eq!(
        (1_048_579 * unit).div_ceil(12_500_000),
        344,
        "tenths of a second"
    );
    page.states(&format!(
        "A first open of an `ebs` volume reads the 65,539 blocks twice as well, in {} commands: up to 16 at once where \
         both rates are stated, and 9 where one is left out. At {} bytes a second the volume carries both readings \
         in 4.3 s, and at {}, the rate of {} operations, in 0.5 s.",
        grouped(2 * sent(65_539)),
        grouped(125_000_000),
        grouped(4_000 * 262_144),
        grouped(4_000)
    ));
    let parted = |objects: u64| read(objects).0 + long_region <= 60 * part.bytes;
    assert_eq!(
        (eight * 1_000 / part.bytes, twenty * 1_000 / part.bytes),
        (3_996, 9_990)
    );
    page.states(&format!(
        "Under a share that its host divides, the same bytes go over the part: 4.0 s and 10.0 s at a part of {} \
         bytes a second, and more than 60 seconds from {} objects on.",
        grouped(part.bytes),
        grouped(largest(parted, most, 1 << 32) + 1)
    ));
    page.states("up to 4 in a load on either device");
    page.states("0.256 MiB a second for each of them up to 4,000 MiB a second");

    page.states("So set `host_roles_max` no higher than each of the five allows on the host:");
    page.states(
        "Where each object fits one command, an owner asks in commands a second its hits, at most twice its changes, \
         and a pass's own commands in the seconds of a checkpoint pass.",
    );
    page.states(&format!(
        "a pass's unit writes and read-backs, which the recovery share admits at {} MiB a second together, on a \
         rotating disk at up to {} by the volume's length while the journal presses, and on an NVMe device",
        share.bytes >> 20,
        crate::storage::AttachShape::pressed_share(DeviceKind::Hdd, None, u64::MAX) >> 20
    ));
    page.states(
        "An object of 20,000 bytes is one command, so an owner asks its volume its hits a second, at most twice its \
         changes and a pass's commands",
    );
    {
        let (whole, half, part) = (262_144_u64, 131_072, 65_536);
        let cut = |operations: u64, bytes: u64| {
            let config = Config {
                volume_iops: Some(operations),
                volume_bytes_per_sec: Some(bytes),
                ..configured(GIB, 1024, 253_888, ENGINE_BYTES).unwrap()
            };
            let shaped = new_plan(&config).shaped();
            (
                u64::from(shaped.shape.read_ahead) + 1,
                u64::from(shaped.read_buffer_bytes),
            )
        };
        let rates = [
            (31_999, 16_000),
            (32_000, 16_000),
            (63_999, 16_000),
            (64_000, 16_000),
            (172_855, 16_000),
            (172_856, 16_000),
        ];
        assert_eq!(
            rates.map(|(operations, transfers)| cut(operations, transfers * whole)),
            [
                (1, whole),
                (2, half),
                (2, half),
                (4, part),
                (4, part),
                (8, part)
            ],
            "the stated operations for each transfer of the stated bytes, and the fast rate"
        );
        page.states(&format!(
        "| `ebs` with no rate stated, or under 2 stated operations for each {whole} stated bytes | 1 | 1 | \
         | `ebs`, from 2 of them on | 1 up to {half} bytes, 2 above | 1 up to {half} bytes, 2 above | \
         | `ebs`, from 4 of them on | 1 for each {part} bytes begun | 1 up to {half} bytes, above that 1 for each {part} begun | \
         | `ebs`, from 8 of them and 172,856 operations a second on | 1 for each {part} bytes begun, above {} bytes 1 for \
         each {fine} begun | 1 up to {half} bytes, above that 1 for each {fine} begun. 1 for each {part} begun where more than \
         16 other write commands are open or the free write slots are too few, and 1 where the volume has stood full of \
         writes |",
        grouped(3 * part),
        whole = grouped(whole),
        half = grouped(half),
        part = grouped(part),
        fine = grouped(whole / 8)
    ));
        let (read, write) = (
            AttachShape::read_part_bytes(DeviceKind::Hdd).unwrap(),
            AttachShape::write_part_bytes(DeviceKind::Hdd).unwrap(),
        );
        page.states(&format!(
        "| `nvme` | 1 up to {half} bytes, 2 above | 1 up to {half} bytes, 2 above | | `hdd`, on a queue pair of 256 \
         entries or more | 1 under {} bytes, up to 8 from there on | 1 up to {} bytes, up to 4 above, or up to 8 with no \
         other write open |",
        grouped(u64::from(read + read / 8 * 7)),
        grouped(u64::from(write)),
        half = grouped(u64::from(AttachShape::expected_grant(DeviceKind::Nvme)))
    ));
        page.states(
        "On an `ebs` volume of 64,000 operations and 4,194,304,000 bytes a second a hit of 253,888 bytes takes 4 read \
         commands, and a fill of it 4 write commands and one for its journal block.",
    );
        page.states(
        "One for each command of a hit's read and of a PUT's write, 4 and 4 for a body of 253,888 bytes there, one for \
         each PUT's journal block, and a pass's commands. A volume that joins commands that adjoin counts fewer",
    );
    }

    let ends = delta - margin;
    page.states(&format!(
        "**The changes that end a tenure that takes each block once:** {} over a region of {}, one for each delta \
         block ahead of the roll's {}, where each change takes a block of its own, and {} over one of {}.",
        grouped(ends),
        grouped(delta),
        grouped(margin),
        grouped(65_539 - margin),
        grouped(65_539)
    ));
    page.states(
        "A rate of changes adds no owner to that count by an owner's restarts: a tenure takes each delta block and \
         each checkpoint slot again, so an owner ends no tenure under its own load",
    );
    page.states("ran one tenure to the run's stop, with no roll.");
    page.states(
        "It is of an owner whose every tenure meets one at its open and so takes each block once, on a shard on an \
         EBS volume whose record names a standby.",
    );
    page.states(
        "published less than it was offered. No PUT was refused: each waited at its place for a free run.",
    );
    page.states(
        "The rule holds for the two other acts of the list above: a request that runs a pass of its own, and one that \
         waits for the pass under way over any other checkpoint or behind that pass's Publish.",
    );
    page.states("The capture ceiling starts a pass once a quarter of the delta blocks stands above the tenure's checkpoint");
    page.states(&format!(
        "**The read of a warm start:** one command for each {} units of the checkpoint slot, at {UNIT_ENTRIES} \
         residents a unit, and up to {commands} commands more for the delta blocks, sixteen outstanding",
        long / unit
    ));
    page.states(&format!(
        "**The supervisor's wait:** none behind a tenure of {least_s} seconds or longer, and {wait_s} second behind \
         a shorter one, which an owner of more than {} changes a second has.",
        ends / least_s
    ));
    page.states("1. Its tenure lasts the changes that end it over `c`.");
    page.states(
        "3. So the share of the time with no answer is the wait and the read over the tenure, the wait and the \
         read together.",
    );
    page.states("4. It refuses no change while two checkpoint passes fit in its tenure");

    let (session, feature) = ((50_000_000_u64, 5_000_u64), (400_000_000_u64, 2_000_u64));
    let small = most_keys(16 * GIB, 4096);
    let rests = [2_048, 200].map(|object| ebs_start_rests(16 * GIB, object, None));
    let resting = rests[0];
    // The share of 1,024 slots and the 10,058 that removals hold on `ebs`, less the 64 slots above the keys.
    assert_eq!(
        (rests, small - resting),
        ([resting; 2], 1_024 + 10_058 - 64),
        "the keys bind for both object sizes, less the slots that stay free"
    );
    let by_keys = |(objects, _): (u64, u64)| objects.div_ceil(resting);
    let spare = |workload: (u64, u64)| resting - workload.0.div_ceil(by_keys(workload));
    page.states(&format!(
        "A session store of {} objects of {} bytes takes {} changes a second, and a feature store of {} objects of \
         200 bytes takes {}. By their keys they take {} and {} owners on volumes of 16 GiB of the kind `ebs` with no \
         stated rate. The start of such an owner over its mapped volume rests `keys_max` less {} objects, {} of them at \
         the most keys, and with one owner fewer neither workload rests whole. An even share leaves each owner room for {} objects \
         more in the session store and for {} in the feature store: take more owners where the keys spread less evenly.",
        grouped(session.0),
        grouped(2_048),
        grouped(session.1),
        grouped(feature.0),
        grouped(feature.1),
        by_keys(session),
        by_keys(feature),
        grouped(small - resting),
        grouped(resting),
        grouped(spare(session)),
        grouped(spare(feature))
    ));
    let of_session = by_keys(session);
    let (hits, changes_in_ten_s) = (
        20 * session.1 / of_session,
        (10 * session.1 + of_session / 2) / of_session,
    );
    let asked = (10 * hits + 2 * changes_in_ten_s) / 10;
    let passed = 20_000_u64;
    let in_a_pass = asked + (64 << 20) / 262_144;
    assert_eq!(
        (of_session, hits, changes_in_ten_s, asked),
        (28, 3_571, 1_786, 3_928)
    );
    assert_eq!((passed / asked, passed / in_a_pass), (5, 4));
    page.states(&format!(
        "By that rule an owner of the session store's {of_session} \
         ([How many owners a rate of changes takes](#how-many-owners-a-rate-of-changes-takes)) that serves 20 hits \
         for each change, {} hits and 178.6 changes a second, asks {} commands a second, and a checkpoint pass at 64 \
         MiB a second asks {} more in its seconds. Seven such owners ask {} commands a second, so an instance type that \
         passes {} to its volumes carries five of them, and four where their passes fall in the same seconds, whatever \
         its network interfaces admit.",
        grouped(hits),
        grouped(asked),
        in_a_pass - asked,
        grouped(7 * asked),
        grouped(passed)
    ));
    page.states("one held to 4,200 completed nearly each.");
    let us = 1_000_000_u64;
    let owner = |(objects, changes): (u64, u64), owners: u64| {
        let tenure = ends * owners * us / changes;
        assert!(tenure >= least_s * us, "no wait of the supervisor's");
        let residents = objects.div_ceil(owners);
        (residents, tenure, read(residents).1)
    };
    let dark = |tenure: u64, commands: u64, answer_us: u64| {
        let read = commands * answer_us / reads_out;
        (read * 100, tenure + read)
    };
    let line = |workload: (u64, u64), owners: u64| {
        let (residents, tenure, commands) = owner(workload, owners);
        let (fast, slow) = (
            dark(tenure, commands, 1_000),
            dark(tenure, commands, 10_000),
        );
        format!(
            "| {owners} | {} | {} | {} | {} | {commands} | {} | {} |",
            grouped(residents),
            tenths(workload.1, owners),
            tenths(tenure, us),
            tenths(3_600 * us, tenure + commands * 1_000 / reads_out),
            hundredths(fast.0, fast.1),
            hundredths(slow.0, slow.1)
        )
    };
    for owners in [by_keys(session), 44, 56, 70, 100] {
        page.states(&line(session, owners));
    }
    for owners in [by_keys(feature), 300, 438] {
        page.states(&line(feature, owners));
    }
    let least = |workload: (u64, u64), answer_us: u64| {
        let under = |owners: &u64| {
            let (_, tenure, commands) = owner(workload, *owners);
            let (read, whole) = dark(tenure, commands, answer_us);
            read <= whole
        };
        (by_keys(workload)..)
            .find(under)
            .expect("a count of owners")
    };
    for answer_us in [1_000, 10_000] {
        assert_eq!(
            (least(session, answer_us), least(feature, answer_us)),
            (by_keys(session), by_keys(feature)),
            "{answer_us}"
        );
    }
    page.states(
        "Whether the device answers in 1 ms or in 10 ms, the count by keys answers nothing for under 1 in 100 of the \
         time on both workloads.",
    );
    let region = |residents: u64, object: u64| {
        let config = configured(16 * GIB, residents + (small - resting), object, 4 * GIB);
        crate::failover::records::delta_blocks(
            &new_plan(&config.expect("the sizing configures")).layout(),
        )
    };
    let of = |workload: (u64, u64), owners: u64, object: u64| {
        let (residents, tenure, _) = owner(workload, owners);
        let blocks = region(residents, object);
        (blocks, tenure * (blocks - margin) / ends)
    };
    let rows = [
        of(session, of_session, 2_048),
        of(feature, by_keys(feature), 200),
        of(session, 44, 2_048),
        of(session, 56, 2_048),
        of(feature, 300, 200),
    ];
    assert_eq!(
        rows.map(|(blocks, _)| blocks),
        [65_539, 65_539, delta, delta, delta],
        "the region of the two counts by keys and of the rows beside them"
    );
    page.states(&format!(
        "Each row is over a region of {} blocks. The owners of the two counts by keys hold more keys than the plan \
         gives that region: over their own {} blocks their tenures last {} s and {} s, and their shares are a fourth \
         of the row's.",
        grouped(delta),
        grouped(65_539),
        tenths(rows[0].1, us),
        grouped(rows[1].1 / us)
    ));
    let at_the_rate = |owners: u64| {
        let (residents, _, _) = owner(session, owners);
        let (_, tenure) = of(session, owners, 2_048);
        let bytes = read(residents).0;
        let reads_us = bytes * us / 125_000_000;
        (
            hundredths(reads_us, us),
            hundredths(reads_us * 100, tenure + reads_us),
        )
    };
    let ((reads_s, dark_28), (_, dark_44)) = (at_the_rate(of_session), at_the_rate(44));
    page.states(&format!(
        "at 125,000,000 bytes a second the session store's owner of {of_session} reads for {reads_s} s and answers nothing \
         for {dark_28} in 100 of the time over its own region, and its owner of 44 for {dark_44}."
    ));
    page.states(&format!(
        "needs room for the new keys of one tenure beside the objects that live at once: {} keys over a delta region of {} \
         blocks, {} over {} and {} over {}.",
        grouped(ends),
        grouped(delta),
        grouped(65_539 - margin),
        grouped(65_539),
        grouped(262_147 - margin),
        grouped(262_147)
    ));
    page.states(
        "It takes them ahead of the living where its PUTs ask for up to five lifetimes: fewer than 20 of 1,000 evicted \
         living objects leave beside an ended one at one, two and five lifetimes in the simulated case of \
         `host::plan::tests::ended_first`.",
    );

    let (whole, quarters) = (units(430, full as usize, 1024), units(430, 6_401, 1024));
    let (count, bytes, writes, _) = row(430, full as usize);
    assert!(count <= coverage_ceiling() && writes == whole);
    page.states(&format!(
        "A shard whose 430 pages are full, {} entries each and {} in all, takes {} MB and {} write units a start.",
        grouped(full),
        grouped(count),
        tenths(bytes, million),
        grouped(writes)
    ));
    let taken = example.delta_blocks - margin;
    let rent = |start: u64| (owners * start * 6 + taken / 2) / taken;
    let quota = 40_000_u64;
    page.states(&format!(
        "so `N` owners whose tenures last `T` seconds ask the table `N x U / T` write units a second for their \
         starts, where `U` is the write units of one start: {} on 430 full pages and {} at three quarters. For the \
         {owners} owners at 6 blocks a second over their {} delta blocks, tenures of {}.{} s, that is {} write units a \
         second on full pages and {} at three quarters, beside the writes of their changes. The provider's default quota for one table is {} \
         write units a second, by its quotas page of 28 December 2026, and it is adjustable: it carries \
         the starts of {} such owners on full pages and of {} at three quarters.",
        grouped(whole),
        grouped(quarters),
        grouped(example.delta_blocks),
        grouped(taken / 6),
        taken % 6 * 10 / 6,
        grouped(rent(whole)),
        grouped(rent(quarters)),
        grouped(quota),
        grouped(quota * taken / (6 * whole)),
        grouped(quota * taken / (6 * quarters))
    ));
    page.states(&format!(
        "at 54 blocks a second they ask nine times as much, {} write units a second on full pages",
        grouped(owners * whole * 54 / taken)
    ));
    let sparse = (3 * (coverage_ceiling() / 2_400) / 4) as usize;
    let prices = [6_401, 2_688, sparse].map(|entries| units(1, entries, 1024));
    let deletes = session.1 / 2;
    page.states(&format!(
        "at three quarters of its entries a page write costs {} write units on 430 pages, {} on 1,024 pages and {} \
         on 2,400 pages. Where each delete takes a page write of its own, the {} deletes a second of the first \
         projection cost {}, {} and {} write units a second on those shapes.",
        prices[0],
        prices[1],
        prices[2],
        grouped(deletes),
        grouped(deletes * prices[0]),
        grouped(deletes * prices[1]),
        grouped(deletes * prices[2])
    ));

    // By hand: an object is written again at 14 touches of each of its pages, and 16 GiB hold 4,194,304 pages.
    let stretch = grouped(14 * 4_194_304);
    page.states(&format!(
        "The 14 touches a page come to {stretch} blocks of 64 KiB over a stretch of 16 GiB, and a rate of small hits \
         holds for objects read under that many blocks a stretch since their laying."
    ));
    page.states(&format!(
        "has not been read past {stretch} blocks of 64 KiB since it was written, 14 for each page."
    ));
    let hourly = |crossed_at_16_places: u64, units: u64| {
        let touches_at_16_places = 16 * units * 14;
        let read = 1_000 * 3_600 * crossed_at_16_places;
        (read + touches_at_16_places * 500) / (touches_at_16_places * 1_000)
    };
    page.states(&format!(
        "For each 1,000 MB a second that hits read from the drive the shares come to {} GB written an hour \
         for bodies of 8 KiB, whose records take three pages, and to {} for 64 KiB",
        hourly(16 + 2, 3),
        hourly(16 * 2, 17)
    ));
    let (hits_mb, drive_gb) = (2_000, 3_750);
    let tenths = (hourly(16 + 2, 3) * hits_mb / 1_000 * 24 * 10 + drive_gb / 2) / drive_gb;
    page.states(&format!(
        "take those gigabytes times your own rate of such reads in 1,000 MB a second, times 24 hours, over the \
         drive's gigabytes: {} MB a second read for bodies of 8 KiB write a drive of {} GB {}.{} times a day. A \
         hit of such a body reads all three pages, 12 KiB. No run gave these figures. They hold for records that start \
         equally often at each page of a block of 64 KiB, and hits that ask again and again for records \
         that lie across two blocks write more.",
        grouped(hits_mb),
        grouped(drive_gb),
        tenths / 10,
        tenths % 10
    ));
    page.states(
        "Every hit of a volume whose reads move under 7,500 bytes for each block they touch",
    );
    page.states("The loader also refuses a `window_us` of 75,758,565 or more");
    page.states(
        "On a simulated rotating disk of 2,000,000 objects, under 7,150 fills a second, a restart ended planned inside its \
         10 seconds where it was asked at the pass's first turn, at its first unit and at half of its units:",
    );
    page.states("The case asks at no other instant. The rate of fills bounds it.");
    page.states(
        "At nine tenths of a drive's rate one owner of 14.5 million objects had fills refused over 65,536 blocks, and \
         two owners of as many each, which shared the rate, had none.",
    );
    let region = 65_539_u64;
    let half = region / 2;
    page.states(&format!(
        "On an `ebs` owner whose first pass lets in more than the reach of {} blocks, a restart that waited for the pass \
         was refused at its end with no fill stopped",
        grouped(2 * half - half / 2)
    ));
    let (read, write) = (
        AttachShape::read_part_bytes(DeviceKind::Hdd).unwrap(),
        AttachShape::write_part_bytes(DeviceKind::Hdd).unwrap(),
    );
    let of = |part: u32| 262_144 / part;
    let least = read / 8 * 7;
    let reads = AttachShape::reads_out(DeviceKind::Hdd) * of(read);
    let commands = AttachShape::queue_commands(DeviceKind::Hdd).unwrap();
    let writes = commands - reads - 4;
    page.states(&format!(
        "A queue pair of 256 entries or more takes a read of {} bytes or more in up to {} parts, the first of {} bytes or \
         more and the others of {} or more, and a write above {} bytes in up to {}.",
        grouped(u64::from(read + least)),
        of(read),
        grouped(u64::from(read)),
        grouped(u64::from(least)),
        grouped(u64::from(write)),
        of(write)
    ));
    page.states(&format!(
        "It holds {commands} commands or more: {reads} for the reads of 8 gets and of a checkpoint pass, 4 for the \
         journal's longest command, and {writes} for {0} writes. So at most {0} writes stand open there.",
        writes / of(write)
    ));
    page.states(&format!(
        "Small puts join in runs of up to {} bytes, and each run is one of the {1} from its first put on. With {1} open, \
         a put whose place adjoins a run that still waits at the owner joins it, and every other put waits for the end \
         of a write.",
        grouped(u64::from(AttachShape::facts(DeviceKind::Hdd).write_join)),
        writes / of(write)
    ));
    page.states(&format!(
        "A large get that finds {0} other reads at the device leaves as one command. With gets and puts asked without a \
         limit, an owner on that volume then carried more bytes than with every large get in 8 parts. With 3 in the \
         place of {0} the gets at nine tenths stayed in whole commands, and their 90th percentile was higher.",
        AttachShape::whole_beside(DeviceKind::Hdd).unwrap()
    ));
    page.states(&format!(
        "A warm start reads its checkpoint and its journal in up to {} parts a command.",
        of(AttachShape::part_bytes(DeviceKind::Hdd).unwrap())
    ));
    page.states(
        "The longer parts go first: on that volume when it was full, with gets asked without a limit, an owner carried \
         more bytes with the longer parts first than with the shorter ones first.",
    );
    page.states(
        "On one `st1` volume the 90th percentile of raw reads of 241,011 bytes was lower in 8 pieces than in 4, at half \
         of its rate and at nine tenths.",
    );
    let shares = AttachShape::shares(DeviceKind::Hdd, 48).expect("a queue of 64 entries");
    page.states(&format!(
        "A queue pair of 64 entries holds 48 commands. Of these, {} stay for the journal's longest command and the \
         read-back and the write that a checkpoint pass has out at once, up to 4 each, and gets and fills share {}.",
        48 - shares.shared,
        shares.shared
    ));
    let (mut free, mut cut) = (48, Vec::new());
    while let Some(parts) = shares.of_write((0, free)) {
        cut.push(parts);
        free -= parts;
    }
    let (whole, one) = cut.split_at(6);
    assert_eq!((whole, one), (&[4; 6][..], &[1; 4][..]));
    page.states(&format!(
        "So with no get at the device {} large writes leave in 4 parts each, and the next {} as one command. At most \
         {} writes stand open.",
        whole.len(),
        one.len(),
        shares.writes
    ));
    let (mut free, mut cut) = (48 - 4, Vec::new());
    while let Some(parts) = shares.of_write((0, free)) {
        cut.push(parts);
        free -= parts;
    }
    let (whole, one) = cut.split_at(5);
    assert_eq!((whole, one), (&[4; 5][..], &[1; 4][..]));
    page.states(&format!(
        "While a write of the journal in 4 parts is out, {} of them leave in 4 parts and the next {} as one command, and \
         a further one waits until one of those commands ends.",
        whole.len(),
        one.len()
    ));
    let cut = |entries: u32| AttachShape::shares(DeviceKind::Hdd, entries - entries / 4).is_some();
    assert_eq!((46..=48).map(cut).collect::<Vec<_>>(), [false, true, true]);
    page.states("A queue pair of 46 entries or fewer cuts none.");
    page.states(
        "On one `st1` volume behind 64 entries, at half of its rate, the 99th percentile of fills was lower with their \
         large writes in parts than with each write as one command, and higher than that of raw writes in 4 parts.",
    );
    page.states(
        "on such a volume, at nine tenths of its rate, the 90th percentile of gets of four sizes was higher than that of \
         raw reads in 4 parts.",
    );
    page.states("the first stretch stood short of the count when the record ended.");
    page.states(
        "On one drive requests waited so under a low load as well, so no load is named here as safe.",
    );
    page.states(
        "**On a volume of 16,000 operations a second with a standby, one operation a body is the most and no plan.**",
    );
    page.states(
        "PUTs of 8,076, 8,192, 15,743 and 241,011 bytes in equal parts by count and the second host attached and idle. \
         A bare program sent each large body in four pieces and each small body alone, and the owner was held to nine \
         tenths of that program's rate: not met, in each of three readings.",
    );
    page.states("No volume stated between 16,000 and 256,000 operations was read with two hosts.");
    let slot = GET_WINDOW;
    assert!(
        flat(&client_page).contains(&format!(
            "{slot} receive buffers for each of the `--slots` at each owner"
        )),
        "the client host page states the buffers of a slot at each owner"
    );
    page.states(&format!(
        "What a process may have open is set by its own `--slots`, with a `--pool packet-receive:` of {slot} buffers \
         for each slot and each owner that it names, beside its `--reserve`: {} a slot for an owner and its standby",
        2 * slot
    ));
    page.states("one start can fill an instance type that passes 625,000,000 bytes a second to its volumes,");
    page.states("A fill's 99th percentile was lower with four places than with one.");
    page.states("| Hits of 1,000 and of 4,096 bytes | 4 | The drive's own command time |");
    let unheld: Vec<u64> = numbers(&page.raw)
        .filter(|number| *number >= 100 && !page.held.contains(number))
        .collect();
    assert_eq!(
        unheld,
        Vec::<u64>::new(),
        "each figure of the page is one this case computed"
    );
}
