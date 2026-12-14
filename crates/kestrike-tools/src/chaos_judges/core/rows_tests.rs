use super::super::INVALID;
use super::super::values::{Count, count, counted, natural, total};
use super::super::values_support::{object, told, value};
use super::{
    distinct, is_count_key, is_decimal, is_digest, is_name, minimum, scenario_counts,
    scenario_profiles,
};
use crate::json::{Text, Value};

#[test]
fn a_name_is_lowercase_groups_joined_by_single_hyphens() {
    for name in ["a", "a-b", "0", "cluster-broad-2"] {
        assert!(is_name(name), "{name}");
    }
    for name in ["", "-a", "a-", "a--b", "A", "a_b", "a b", "a\n", "\u{e9}"] {
        assert!(!is_name(name), "{name:?}");
    }
    assert!(is_count_key("a_0") && !is_count_key("") && !is_count_key("a-b") && !is_count_key("A"));
    assert!(
        is_decimal("0")
            && is_decimal("10")
            && !is_decimal("01")
            && !is_decimal("")
            && !is_decimal("1a")
    );
    let digest = "0123456789abcdef".repeat(4);
    assert!(is_digest(&Text::from(digest.as_str())));
    let refused = [
        digest.to_uppercase(),
        digest.replace('f', "g"),
        digest[1..].to_owned(),
        format!("{digest}0"),
        format!("{digest}\n"),
        String::new(),
    ];
    for refused in refused {
        assert!(!is_digest(&Text::from(refused.as_str())), "{refused:?}");
    }
}

#[test]
fn a_count_is_an_integer_of_at_least_0_at_any_width() {
    let read = |digits: &str| natural(&value(digits)).expect("a count");
    assert_eq!(read("0"), Count::ZERO);
    assert_eq!(read("18446744073709551615"), Count::from(u64::MAX));
    let (past, far) = (read("18446744073709551616"), read(&"9".repeat(4300)));
    assert_eq!(past.to_string(), "18446744073709551616");
    assert_eq!((past.narrow(), read("7").narrow()), (None, Some(7)));
    assert_eq!(
        value("18446744073709551616"),
        Value::Integer(past.integer())
    );
    let most = Count::from(u64::MAX);
    assert!(most < past && past < far && past > u64::MAX);
    assert!(past != u64::MAX && read("7") == 7 && read("7") < 8);
    for refused in [
        "-1",
        "-18446744073709551616",
        "true",
        "1.0",
        "\"1\"",
        "null",
        "[1]",
    ] {
        assert_eq!(natural(&value(refused)), None, "{refused}");
    }
    let what = Text::from("profile alpha");
    assert_eq!(
        count(&value(r#"{"runs": 7}"#), "runs", &what).map_err(|v| told(&v)),
        Ok(Count::from(7))
    );
    assert_eq!(
        count(&value(r#"{"runs": 18446744073709551616}"#), "runs", &what).map_err(|v| told(&v)),
        Ok(past.clone())
    );
    let sentences = [
        (
            r#"{"runs": -1}"#,
            "profile alpha records runs as -1, which is no count",
        ),
        (
            r#"{"runs": true}"#,
            "profile alpha records runs as True, which is no count",
        ),
        (
            r#"{}"#,
            "profile alpha records runs as None, which is no count",
        ),
        (
            r#"["runs"]"#,
            "profile alpha records runs as None, which is no count",
        ),
    ];
    for (entry, sentence) in sentences {
        let refused = count(&value(entry), "runs", &what).expect_err("no count");
        assert_eq!(told(&refused), (INVALID, sentence.to_owned()), "{entry}");
    }
    let key = Text::from("a rule");
    let refused = counted(&value("\"x\""), &key, &what).expect_err("no count");
    assert_eq!(
        told(&refused).1,
        "profile alpha records a rule as 'x', which is no count"
    );
}

#[test]
fn a_sum_of_counts_is_exact_through_4300_digits_and_above_every_count_past_them() {
    let read = |digits: &str| natural(&value(digits)).expect("a count");
    let most = Count::from(u64::MAX);
    let sum = total([&most, &most, &Count::from(2)]);
    assert_eq!(sum.exact(), Some(&read("36893488147419103232")));
    let seven = total([&Count::from(3), &Count::from(4)]);
    assert_eq!(seven.exact(), Some(&Count::from(7)));
    assert!(seven == Count::from(7) && seven > Count::from(6) && seven < Count::from(8));
    assert!(seven != most && seven < most && sum > most);
    assert_eq!(total([]).exact(), Some(&Count::ZERO));
    let past = read("18446744073709551616");
    assert_eq!(most.plus(&Count::from(1)).exact(), Some(&past));
    let wide = read("100000000000000000000");
    let mixed = total([&wide, &Count::from(5), &past, &most]);
    assert_eq!(mixed.exact(), Some(&read("136893488147419103236")));
    let last = read(&"9".repeat(4300));
    let (held, over) = (last.plus(&Count::ZERO), last.plus(&Count::from(1)));
    assert_eq!(held.exact(), Some(&last));
    assert!(held == last && !(held > last) && !(held < last));
    assert_eq!(over.exact(), None);
    assert!(over > last && over != last && !(over < last));
    assert_eq!(total([&wide, &last, &Count::from(1)]).exact(), None);
    let capped = [&seven, &mixed, &held, &over].map(|sum| sum.capped());
    assert_eq!(capped, [7, u64::MAX, u64::MAX, u64::MAX]);
    assert_eq!(
        [Count::from(9).capped(), most.capped(), past.capped()],
        [9, u64::MAX, u64::MAX]
    );
    assert_eq!(mixed.printed().ok(), mixed.exact());
    let fault = over.printed().expect_err("a sum past the digits");
    let sentence = "judge fault: ValueError: Exceeds the limit (4300) for integer string conversion; \
                    use sys.set_int_max_str_digits() to increase the limit";
    assert_eq!(told(&fault), (INVALID, sentence.to_owned()));
}

#[test]
fn a_count_is_held_to_a_multiple_of_another_at_any_width() {
    let read = |digits: &str| natural(&value(digits)).expect("a count");
    let within = |count: &str, base: &str| read(count).at_most_times(&read(base), u32::MAX);
    assert!(within("4294967295", "1") && !within("4294967296", "1"));
    assert!(within("0", "0") && !within("1", "0"));
    // 2^64 - 1 times 2^32 - 1 is 79228162495817593515539431425.
    assert!(within(
        "79228162495817593515539431425",
        "18446744073709551615"
    ));
    assert!(!within(
        "79228162495817593515539431426",
        "18446744073709551615"
    ));
    // 2^64 times 2^32 - 1 is 79228162495817593519834398720.
    assert!(within(
        "79228162495817593519834398720",
        "18446744073709551616"
    ));
    assert!(!within(
        "79228162495817593519834398721",
        "18446744073709551616"
    ));
    assert!(within("18446744073709551616", "18446744073709551616"));
    assert!(!within("18446744073709551616", "4294967296"));
    assert!(within("18446744073709551616", "4294967298"));
    assert!(!within("18446744073709551616", "0"));
    let last = "9".repeat(4300);
    assert!(within(&last, &last) && !within(&last, &"9".repeat(4290)));
}

#[test]
fn a_minimum_is_an_integer_of_at_least_1() {
    let row = object(
        r#"{"id": "i-one", "threshold": {"floor": 1, "none": 0, "half": 0.5, "flag": true,
            "most": 18446744073709551615, "past": 18446744073709551616}}"#,
    );
    assert_eq!(
        minimum(&row, "threshold", "floor").map_err(|v| told(&v)),
        Ok(Count::from(1))
    );
    assert_eq!(
        minimum(&row, "threshold", "most").map_err(|v| told(&v)),
        Ok(Count::from(u64::MAX))
    );
    let past = minimum(&row, "threshold", "past").expect("a floor of 2^64");
    assert_eq!(past.to_string(), "18446744073709551616");
    let refused = [
        ("none", "0"),
        ("half", "0.5"),
        ("flag", "True"),
        ("absent", "None"),
    ];
    for (key, shown) in refused {
        let verdict = minimum(&row, "threshold", key).expect_err("no minimum");
        let sentence =
            format!("i-one: threshold.{key} is {shown}: a minimum is an integer of at least 1");
        assert_eq!(told(&verdict), (INVALID, sentence));
    }
    let verdict =
        minimum(&object(r#"{"threshold": 3}"#), "threshold", "floor").expect_err("no group");
    assert_eq!(
        told(&verdict).1,
        "None: threshold.floor is None: a minimum is an integer of at least 1"
    );
}

#[test]
fn the_sweep_list_is_the_reference_up_to_its_first_semicolon_with_every_name_kept() {
    let listed = |reference: &str| {
        let row = object(&format!(
            r#"{{"id": "s-one", "load": {{"reference": {reference}}}}}"#
        ));
        scenario_profiles(&row).map_err(|verdict| told(&verdict))
    };
    let names = |names: &[&str]| {
        Ok(names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>())
    };
    assert_eq!(listed(r#""alpha""#), names(&["alpha"]));
    assert_eq!(listed(r#""alpha;\ud800""#), names(&["alpha"]));
    assert_eq!(
        listed(r#""alpha, beta ,alpha; note, with; more""#),
        names(&["alpha", "beta", "alpha"])
    );
    assert_eq!(listed(r#""\u2003alpha\u001f""#), names(&["alpha"]));
    let sentence = "s-one: load.reference names no profile set before its first `;`";
    for reference in [
        r#""""#,
        r#""alpha,""#,
        r#"";alpha""#,
        r#""Alpha""#,
        r#""a b""#,
        "7",
        "null",
        r#""alpha,\ud800""#,
    ] {
        assert_eq!(
            listed(reference),
            Err((INVALID, sentence.to_owned())),
            "{reference}"
        );
    }
    let kept = distinct(&["b".to_owned(), "a".to_owned(), "b".to_owned()]);
    assert_eq!(kept, ["b", "a"]);
}

#[test]
fn the_counts_are_the_load_s_count_parameters_in_the_row_s_order() {
    let counted = |load: &str| {
        let row = object(&format!(r#"{{"id": "s-one", "load": {load}}}"#));
        scenario_counts(&row).map_err(|verdict| told(&verdict))
    };
    let load = r#"{"reference": "a", "count_z": 0, "workers": 1, "count_a_1": 18446744073709551616,
                   "multiple": 2, "batch_s": 1, "for_s": 1}"#;
    assert_eq!(
        counted(load),
        Ok(object(r#"{"z": 0, "a_1": 18446744073709551616}"#))
    );
    assert_eq!(
        counted("[]"),
        Err((INVALID, "s-one: load is no object".to_owned()))
    );
    let rule = "; a load parameter is one of batch_s, for_s, multiple, reference, workers or count_<key> \
                with a whole number of at least 0";
    let refused = [
        (r#"{"counts_restarts": 1}"#, "load.counts_restarts is 1"),
        (r#"{"count_": 1}"#, "load.count_ is 1"),
        (r#"{"count_A": 1}"#, "load.count_A is 1"),
        (r#"{"count_a": -1}"#, "load.count_a is -1"),
        (r#"{"count_a": true}"#, "load.count_a is True"),
        (r#"{"count_a": 1.0}"#, "load.count_a is 1.0"),
        (r#"{"note": "x"}"#, "load.note is 'x'"),
    ];
    for (load, words) in refused {
        assert_eq!(
            counted(load),
            Err((INVALID, format!("s-one: {words}{rule}"))),
            "{load}"
        );
    }
}
