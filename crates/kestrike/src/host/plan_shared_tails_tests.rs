use super::{Config, DeviceKind, ENGINE_BYTES, KIB, Plan, Refused, configured, cpus, mapped};
use crate::storage::{AttachShape, StorageCharges};

const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;
const EBS: DeviceKind = DeviceKind::Ebs;
const NVME: DeviceKind = DeviceKind::Nvme;
const HDD: DeviceKind = DeviceKind::Hdd;

fn sized((volume_bytes, keys_max, engine_bytes): (u64, u64, u64)) -> Config {
    Config {
        volume_bytes,
        keys_max,
        object_bytes: 4 * KIB,
        engine_bytes,
        ..configured()
    }
}

fn plan(kind: DeviceKind, config: &Config, shared: bool) -> Result<Plan, Refused> {
    let region = AttachShape::delta_region(kind);
    Plan::sharing(config, cpus(), Some(&mapped(kind)), (region, shared))
}

fn charge(plan: &Plan) -> usize {
    let charges = StorageCharges::of(&plan.storage, Some(&plan.index));
    charges.unwrap().total().unwrap()
}

fn bare(plan: &Plan) -> usize {
    let mut bare = plan.clone();
    bare.configured.volume.kept_tails = 0;
    bare.storage = bare.configured.validate().unwrap();
    charge(&bare)
}

#[test]
fn a_plan_without_the_switch_holds_each_figure_to_the_byte() {
    let (one, near, ten) = (
        (64 * GIB, 1_000_000, ENGINE_BYTES),
        (64 * GIB, 1_780_000, ENGINE_BYTES),
        (128 * GIB, 10_000_000, 4 * GIB),
    );
    let rows = [
        (EBS, one, 164_859_216, None, 1_415_444_933, 2_757_622_213),
        (EBS, near, 263_691_600, None, 1_705_789_092, 3_047_966_372),
        (EBS, ten, 1_557_175_632, None, 4_772_294_642, 11_007_286_209),
        (
            NVME,
            one,
            268_426_576,
            Some(761_740),
            3_715_652_662,
            5_057_829_942,
        ),
        (
            NVME,
            near,
            268_426_576,
            Some(35_031),
            4_006_134_035,
            5_348_311_315,
        ),
        (
            NVME,
            ten,
            2_917_154_128,
            Some(10_000_064),
            7_074_087_030,
            13_309_078_597,
        ),
        (HDD, one, 164_855_120, None, 3_721_660_312, 5_063_837_592),
        (HDD, near, 263_687_504, None, 4_012_004_471, 5_354_181_751),
        (HDD, ten, 1_557_167_440, None, 7_078_510_020, 13_313_501_587),
    ];
    for (kind, sizing, engine, places, allowance, budgets) in rows {
        let plan = Plan::of(&sized(sizing), cpus(), Some(&mapped(kind)));
        let plan = plan.expect("the sizing plans");
        let kept = plan.kept_tails().map(|(places, _)| places);
        assert_eq!(
            (charge(&plan), kept, plan.allowance(), plan.budgets()),
            (engine, places, allowance, budgets),
            "{kind} {sizing:?}: the engine charge, the kept tails, the start's allowance and the budgets of an \
             owner whose build has the switch and leaves it off"
        );
    }
}

#[test]
fn the_switch_charges_a_byte_a_unit_and_eight_a_slot_and_keeps_a_tail_a_slot_on_each_kind() {
    let small = (64 * GIB, 1_000_000, ENGINE_BYTES);
    let one = (64 * GIB, 1_000_000, GIB);
    let near = (64 * GIB, 1_780_000, GIB);
    let ten = (128 * GIB, 10_000_000, 4 * GIB);
    let wide = (TIB, 1_000_000, GIB);
    let (slots, near_slots, ten_slots) = (1_000_064, 1_780_064, 10_000_064);
    let rows = [
        (EBS, small, 16_663_248 + 16 + 8 * slots, 580_161),
        (EBS, one, 16_663_248 + 16 + 8 * slots, slots),
        (EBS, near, 16_587_152 + 16 + 8 * near_slots, near_slots),
        (EBS, ten, 32_562_416 + 16 + 8 * ten_slots, ten_slots),
        (EBS, wide, 64 * slots + 16 + 8 * slots, slots),
        (NVME, small, 16_614_096 + 16 + 8 * slots, 580_763),
        (NVME, one, 16_614_096 + 16 + 8 * slots, slots),
        (NVME, near, 16_538_000 + 16 + 8 * near_slots, near_slots),
        (NVME, ten, 32_513_264 + 16 + 8 * ten_slots, ten_slots),
        (NVME, wide, 64 * slots + 16 + 8 * slots, slots),
        (HDD, small, 16_614_096 + 16 + 8 * slots, 580_582),
        (HDD, one, 16_614_096 + 16 + 8 * slots, slots),
        (HDD, near, 16_538_000 + 16 + 8 * near_slots, near_slots),
        (HDD, ten, 32_513_264 + 16 + 8 * ten_slots, ten_slots),
        (HDD, wide, 64 * slots + 16 + 8 * slots, slots),
    ];
    for (kind, sizing, tables, places) in rows {
        let config = sized(sizing);
        let off = plan(kind, &config, false).expect("the sizing plans");
        let on = plan(kind, &config, true).expect("the sizing plans with the switch on");
        let slots = on.storage.volume().slot_count;
        let paid = bare(&on) - bare(&off);
        assert!(
            paid.abs_diff(tables) < 4_096,
            "{kind} {sizing:?}: the tables took {paid} bytes, not the {tables} of a byte for each unit under 64 a slot, a \
             head of 16 and 8 for each slot, within a page of rounding"
        );
        assert_eq!(on.kept_tails(), Some((places, slots)), "{kind} {sizing:?}");
        let kept = charge(&on) - bare(&on);
        assert!(
            kept.abs_diff(136 * places) < 4_096,
            "{kind} {sizing:?}: {places} kept tails took {kept} bytes"
        );
        assert!(charge(&on) <= config.engine_bytes as usize, "{kind}");
        assert_eq!(on.headroom(), off.headroom(), "{kind} {sizing:?}");
    }
}

#[test]
fn the_switch_adds_the_warm_load_s_places_and_second_map_to_the_start_s_allowance_and_the_budgets()
{
    let one = (64 * GIB, 1_000_000, GIB);
    let near = (64 * GIB, 1_780_000, GIB);
    let ten = (128 * GIB, 10_000_000, 4 * GIB);
    let (slots, near_slots, ten_slots) = (1_000_064, 1_780_064, 10_000_064);
    let rows = [
        (EBS, one, 32 * slots + 8 * 260_364),
        (EBS, near, 32 * near_slots + 8 * 259_175),
        (EBS, ten, 32 * ten_slots + 8 * 508_788),
        (NVME, one, 32 * slots + 8 * 259_596),
        (NVME, near, 32 * near_slots + 8 * 258_407),
        (NVME, ten, 32 * ten_slots + 8 * 508_020),
        (HDD, one, 32 * slots + 8 * 259_596),
        (HDD, near, 32 * near_slots + 8 * 258_407),
        (HDD, ten, 32 * ten_slots + 8 * 508_020),
    ];
    for (kind, sizing, terms) in rows {
        let added = terms + terms / 32;
        let config = sized(sizing);
        let off = plan(kind, &config, false).expect("the sizing plans");
        let on = plan(kind, &config, true).expect("the sizing plans with the switch on");
        let grown = on.allowance() - off.allowance();
        assert!(
            grown.abs_diff(added) <= 1,
            "{kind} {sizing:?}: the allowance grew by {grown} bytes, not the {added} of 32 for each slot and 8 for each 64 \
             payload units, with a 32nd of them"
        );
        assert_eq!(on.budgets() - off.budgets(), grown as u64, "{kind}");
    }
}

#[test]
fn the_switch_takes_an_eighth_of_the_default_budget_s_most_keys_at_64_gib_and_a_third_at_one_tib() {
    let rows = [
        (EBS, 64 * GIB, 1_817_612, 1_586_407, 854_833),
        (NVME, 64 * GIB, 1_817_671, 1_586_823, 855_131),
        (HDD, 64 * GIB, 1_817_637, 1_586_791, 855_041),
        (EBS, TIB, 1_533_878, 978_080, 633_784),
        (NVME, TIB, 1_533_937, 978_116, 633_886),
        (HDD, TIB, 1_533_902, 978_096, 633_800),
    ];
    for (kind, volume, off, on, whole) in rows {
        let plans = |keys, shared| plan(kind, &sized((volume, keys, ENGINE_BYTES)), shared);
        for (most, shared) in [(off, false), (on, true)] {
            assert!(plans(most, shared).is_ok(), "{kind} {volume} {shared}");
            let past = plans(most + 1, shared).expect_err("one key more");
            assert!(
                past.refusal.starts_with("storage: EngineBudgetExceeded"),
                "{kind} {volume} {shared}: {}",
                past.refusal
            );
        }
        let places = |keys| {
            let plan = plans(keys, true).expect("fewer keys plan");
            plan.kept_tails().expect("the switch keeps tails")
        };
        let ((held, slots), (short, more)) = (places(whole), places(whole + 1));
        assert_eq!((held, short < more), (slots, true), "{kind} {volume}");
    }
}
