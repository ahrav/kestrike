use super::{Interval, student_95};

/// `table` holds the one-sided 95 percent quantile of Student's t for each `freedom`.
#[test]
fn the_quantile_is_the_table_s_from_nine_degrees_on() {
    for (freedom, table) in [
        (9.0, 1.8331),
        (10.0, 1.8125),
        (14.0, 1.7613),
        (19.0, 1.7291),
        (29.0, 1.6991),
        (99.0, 1.6604),
    ] {
        let quantile = student_95(freedom);
        assert!((quantile - table).abs() < 0.00006, "{freedom}: {quantile}");
    }
}

/// The log ratios have mean -0.077141 and sample standard deviation 0.024025. With 9 degrees of
/// freedom, the t interval has half-width 0.013927 on the log scale.
#[test]
fn ten_ratios_give_the_mean_and_both_bounds_worked_by_hand() {
    let ratios = [0.90, 0.92, 0.94, 0.91, 0.95, 0.93, 0.89, 0.96, 0.92, 0.94];
    let read = Interval::of(&ratios);
    let digits = [read.ratio, read.low, read.high].map(|value| format!("{value:.4}"));
    assert_eq!(digits, ["0.9258", "0.9130", "0.9387"]);
}

#[test]
fn no_quantile_falls_short_of_the_true_one_from_nine_degrees_up() {
    for (freedom, least) in [
        (9.0, 1.833_112_932_7),
        (10.0, 1.812_461_122_8),
        (19.0, 1.729_132_811_5),
        (30.0, 1.697_260_886_6),
        (120.0, 1.657_650_899_4),
    ] {
        let held = student_95(freedom);
        assert!(held >= least && held < least + 1e-5, "{freedom}: {held}");
    }
}
