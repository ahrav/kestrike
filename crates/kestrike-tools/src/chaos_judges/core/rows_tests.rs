use super::super::INVALID;
use super::super::evidence_support::{object, told, value};
use super::super::values::{count, counted, natural, total};
use super::{
    distinct, is_count_key, is_decimal, is_digest, is_name, minimum, scenario_counts,
    scenario_profiles,
};
use crate::json::Text;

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
fn a_count_is_an_integer_from_0_through_the_width_of_a_sweep_s_counts() {
    assert_eq!(natural(&value("0")), Some(0));
    assert_eq!(natural(&value("18446744073709551615")), Some(u64::MAX));
    for refused in [
        "18446744073709551616",
        "-1",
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
        Ok(7)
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
        (
            r#"{"runs": 18446744073709551616}"#,
            "profile alpha records runs as 18446744073709551616, which is no count",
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
    assert_eq!(total([u64::MAX, u64::MAX, 2]), 2 * u128::from(u64::MAX) + 2);
}

#[test]
fn a_minimum_is_an_integer_of_at_least_1() {
    let row = object(
        r#"{"id": "i-one", "threshold": {"floor": 1, "none": 0, "half": 0.5, "flag": true,
            "most": 18446744073709551615, "past": 18446744073709551616}}"#,
    );
    assert_eq!(
        minimum(&row, "threshold", "floor").map_err(|v| told(&v)),
        Ok(1)
    );
    assert_eq!(
        minimum(&row, "threshold", "most").map_err(|v| told(&v)),
        Ok(u64::MAX)
    );
    let refused = [
        ("past", "18446744073709551616"),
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
