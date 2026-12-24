use super::{
    CLASSES_MAX, DURATION_MAX_S, POPULATION_MAX, Problem, SEED_LIMIT, Shape, WEIGHT_SUM_MAX,
    Workload,
};
use crate::measure::sha256;

const ZEROS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn base() -> String {
    format!(
        concat!(
            r#"{{"kind":"ebs","inputs":[{{"path":"a.rs","sha256":"{zeros}"}}],"#,
            r#""sizes":{{"object_bytes":[4096,65536],"metadata_bytes":[64,128],"weights":[3,1],"#,
            r#""large_object_bytes":65536,"volume_gib":8,"population_objects":100,"keys":"uniform"}},"#,
            r#""rates":{{"concurrency":4,"requests_per_second":50,"miss_share":0.125,"raw_flush":false}},"#,
            r#""durations":{{"steady_s":10,"saturation_s":5,"restart_span_s":20,"refill_cap_s":60}},"#,
            r#""seeds":[1,2]}}"#,
            "\n"
        ),
        zeros = ZEROS
    )
}

/// The unique-match assertion catches fixture edits that remove or duplicate the replacement target.
fn changed(from: &str, to: &str) -> String {
    let text = base();
    assert_eq!(
        text.matches(from).count(),
        1,
        "{from:?} stands once in the base"
    );
    text.replacen(from, to, 1)
}

fn refused(text: &str) -> (String, Problem) {
    let refusal = Workload::read(text.as_bytes()).expect_err("the file is refused");
    (refusal.path().to_owned(), refusal.problem().clone())
}

#[test]
fn the_base_file_reads_every_figure() {
    let text = base();
    let workload = Workload::read(text.as_bytes()).expect("the base reads");
    assert_eq!(workload.sha256(), sha256::hex(text.as_bytes()));
    assert_eq!(workload.kind(), "ebs");
    assert_eq!(workload.inputs().len(), 1);
    assert_eq!(workload.inputs()[0].path(), "a.rs");
    assert_eq!(workload.inputs()[0].sha256(), ZEROS);
    assert_eq!(workload.object_bytes(), [4096, 65536]);
    assert_eq!(workload.metadata_bytes(), [64, 128]);
    assert_eq!(workload.weights(), [3, 1]);
    assert_eq!(workload.large_object_bytes(), 65536);
    assert_eq!(workload.volume_gib(), 8);
    assert_eq!(workload.population_objects(), 100);
    assert_eq!(workload.concurrency(), 4);
    assert_eq!(workload.requests_per_second(), 50);
    let share = workload.miss_share();
    assert_eq!((share.numerator(), share.denominator()), (125, 1000));
    assert!(!workload.raw_flush());
    assert_eq!(workload.steady_s(), 10);
    assert_eq!(workload.saturation_s(), 5);
    assert_eq!(workload.restart_span_s(), 20);
    assert_eq!(workload.refill_cap_s(), 60);
    assert_eq!(workload.seeds(), [1, 2]);
    let flushed = changed("\"raw_flush\":false", "\"raw_flush\":true");
    let flushed = Workload::read(flushed.as_bytes()).expect("raw_flush true reads");
    assert!(flushed.raw_flush());
}

#[test]
fn sixty_four_classes_read_and_a_digest_of_lowercase_letters_reads() {
    let many = |value: &str| vec![value; 64].join(",");
    let text = changed(
        "\"object_bytes\":[4096,65536],\"metadata_bytes\":[64,128],\"weights\":[3,1]",
        &format!(
            "\"object_bytes\":[{},65536],\"metadata_bytes\":[{}],\"weights\":[{}]",
            vec!["4096"; 63].join(","),
            many("64"),
            many("1"),
        ),
    );
    let workload = Workload::read(text.as_bytes()).expect("64 classes read");
    assert_eq!(workload.object_bytes().len(), 64);
    let letters = "0123456789abcdef".repeat(4);
    let text = changed(
        &format!("\"sha256\":\"{ZEROS}\""),
        &format!("\"sha256\":\"{letters}\""),
    );
    let workload = Workload::read(text.as_bytes()).expect("a digest with a to f reads");
    assert_eq!(workload.inputs()[0].sha256(), letters);
}

#[test]
fn weights_read_up_to_a_sum_of_2_to_the_32_and_are_refused_above_it() {
    assert_eq!(WEIGHT_SUM_MAX, 4_294_967_296);
    let text = changed("\"weights\":[3,1]", "\"weights\":[4294967295,1]");
    let workload = Workload::read(text.as_bytes()).expect("a sum of 2^32 reads");
    assert_eq!(workload.weights(), [4_294_967_295, 1]);
    let refusal = ("sizes.weights".to_owned(), Problem::WeightSum);
    let text = changed("\"weights\":[3,1]", "\"weights\":[4294967296,1]");
    assert_eq!(refused(&text), refusal);
    let quarter = 1u64 << 62;
    let text = changed(
        "\"object_bytes\":[4096,65536],\"metadata_bytes\":[64,128],\"weights\":[3,1]",
        &format!(
            "\"object_bytes\":[4096,8192,65536],\"metadata_bytes\":[64,64,128],\"weights\":[{quarter},{quarter},{quarter}]"
        ),
    );
    assert_eq!(refused(&text), refusal);
    let wrapping = "[9223372036854775808,9223372036854775808,5]";
    let text = text.replacen(&format!("[{quarter},{quarter},{quarter}]"), wrapping, 1);
    assert_eq!(refused(&text), refusal);
    let text = changed("\"weights\":[3,1]", "\"weights\":[18446744073709551615,1]");
    assert_eq!(refused(&text), refusal);
}

#[test]
fn large_object_bytes_names_any_one_of_object_bytes() {
    let text = changed(
        "\"large_object_bytes\":65536",
        "\"large_object_bytes\":4096",
    );
    let workload = Workload::read(text.as_bytes()).expect("the first class reads as the large one");
    assert_eq!(workload.object_bytes(), [4096, 65536]);
    assert_eq!(workload.large_object_bytes(), 4096);
}

#[test]
fn each_array_reads_in_the_order_the_file_holds() {
    let text = changed(
        "\"object_bytes\":[4096,65536],\"metadata_bytes\":[64,128],\"weights\":[3,1]",
        "\"object_bytes\":[65536,4096],\"metadata_bytes\":[128,64],\"weights\":[1,3]",
    );
    let text = text.replacen("\"seeds\":[1,2]", "\"seeds\":[2,1]", 1);
    let one = format!("{{\"path\":\"a.rs\",\"sha256\":\"{ZEROS}\"}}");
    let two = format!("{one},{{\"path\":\"9.rs\",\"sha256\":\"{ZEROS}\"}}");
    assert_eq!(text.matches(&one).count(), 1);
    let text = text.replacen(&one, &two, 1);
    let workload = Workload::read(text.as_bytes()).expect("the file reads");
    assert_eq!(workload.object_bytes(), [65536, 4096]);
    assert_eq!(workload.metadata_bytes(), [128, 64]);
    assert_eq!(workload.weights(), [1, 3]);
    assert_eq!(workload.seeds(), [2, 1]);
    let paths: Vec<&str> = workload.inputs().iter().map(|input| input.path()).collect();
    assert_eq!(paths, ["a.rs", "9.rs"]);
}

/// `miss_share` uses 10^d as its denominator, where d counts fractional digits, including trailing
/// zeros.
#[test]
fn miss_share_reads_exactly_as_its_decimal_token() {
    for (token, numerator, denominator) in [
        ("0", 0, 1),
        ("0.0", 0, 10),
        ("0.25", 25, 100),
        ("0.250", 250, 1000),
        ("0.000000001", 1, 1_000_000_000),
        ("0.999999999", 999_999_999, 1_000_000_000),
    ] {
        let text = changed("\"miss_share\":0.125", &format!("\"miss_share\":{token}"));
        let share = Workload::read(text.as_bytes()).expect(token).miss_share();
        assert_eq!(
            (share.numerator(), share.denominator()),
            (numerator, denominator),
            "{token}"
        );
    }
    for token in [
        "1",
        "1.0",
        "-0.1",
        "-0",
        "0.5e0",
        "5e-1",
        "0.1234567890",
        "\"0.5\"",
        "null",
    ] {
        let text = changed("\"miss_share\":0.125", &format!("\"miss_share\":{token}"));
        assert_eq!(
            refused(&text),
            ("rates.miss_share".to_owned(), Problem::Share),
            "{token}"
        );
    }
}

#[test]
fn each_bound_admits_its_edges_and_refuses_one_past_them() {
    assert_eq!(POPULATION_MAX, 4_294_967_296);
    assert_eq!(SEED_LIMIT, 16_777_216);
    let cases = [
        ("population_objects", 100, 1, POPULATION_MAX, "sizes"),
        ("volume_gib", 8, 1, u64::MAX, "sizes"),
        ("concurrency", 4, 1, 1024, "rates"),
        ("requests_per_second", 50, 1, 1_000_000, "rates"),
        ("steady_s", 10, 1, DURATION_MAX_S, "durations"),
        ("saturation_s", 5, 1, DURATION_MAX_S, "durations"),
        ("restart_span_s", 20, 1, DURATION_MAX_S, "durations"),
        ("refill_cap_s", 60, 1, DURATION_MAX_S, "durations"),
    ];
    for (key, base_value, low, high, parent) in cases {
        let at = |value: u64| {
            changed(
                &format!("\"{key}\":{base_value}"),
                &format!("\"{key}\":{value}"),
            )
        };
        let refusal = (format!("{parent}.{key}"), Problem::Range { low, high });
        for edge in [low, high] {
            assert!(
                Workload::read(at(edge).as_bytes()).is_ok(),
                "{key} at {edge}"
            );
        }
        assert_eq!(refused(&at(low - 1)), refusal);
        if let Some(past) = high.checked_add(1) {
            assert_eq!(refused(&at(past)), refusal);
        }
    }
    let seeds = |list: String| changed("\"seeds\":[1,2]", &format!("\"seeds\":[{list}]"));
    let top = SEED_LIMIT - 1;
    let read = Workload::read(seeds(format!("0,{top}")).as_bytes()).expect("both edges read");
    assert_eq!(read.seeds(), [0, top]);
    let range = Problem::Range { low: 0, high: top };
    assert_eq!(
        refused(&seeds(format!("1,{SEED_LIMIT}"))),
        ("seeds[1]".into(), range)
    );
}

const REFUSALS: &str = r#"
"kind":"ebs", |  | kind: the key is missing
{"kind" | {"extra":1,"kind" | extra: the key is unknown
"keys":"uniform" | "keys":"uniform","zipf":1 | sizes.zipf: the key is unknown
,"raw_flush":false |  | rates.raw_flush: the key is missing
,"refill_cap_s":60 |  | durations.refill_cap_s: the key is missing
"path":"a.rs", |  | inputs[0].path: the key is missing
"}] | ","size":1}] | inputs[0].size: the key is unknown
"kind":"ebs" | "kind":1 | kind: is not a string
"kind":"ebs" | "kind":"" | kind: is not 1 to 32 bytes of lower-case ASCII letters, digits and hyphens
"inputs":[{ | "inputs":[1,{ | inputs[0]: is not an object
"inputs":[{"path":"a.rs","sha256":"{zeros}"}] | "inputs":{} | inputs: is not an array
"path":"a.rs" | "path":"" | inputs[0].path: is empty
"path":"a.rs" | "path":[] | inputs[0].path: is not a string
"}] | "},{"path":"a.rs","sha256":"{zeros}"}] | inputs[1].path: repeats an earlier item
"sha256":"0 | "sha256":" | inputs[0].sha256: is not 64 lowercase hexadecimal digits
"sha256":"0 | "sha256":"A | inputs[0].sha256: is not 64 lowercase hexadecimal digits
"sizes":{ | "sizes":[],"y":{ | y: the key is unknown
"sizes":{"object_bytes":[4096,65536],"metadata_bytes":[64,128],"weights":[3,1],"large_object_bytes":65536,"volume_gib":8,"population_objects":100,"keys":"uniform"} | "sizes":"x" | sizes: is not an object
"object_bytes":[4096,65536] | "object_bytes":[] | sizes.object_bytes: is not 1 to 64 items, one per class
"object_bytes":[4096,65536] | "object_bytes":[{many}] | sizes.object_bytes: is not 1 to 64 items, one per class
"sha256":"0 | "sha256":"00 | inputs[0].sha256: is not 64 lowercase hexadecimal digits
"sha256":"0 | "sha256":"g | inputs[0].sha256: is not 64 lowercase hexadecimal digits
"object_bytes":[4096,65536],"metadata_bytes":[64,128],"weights":[3,1],"large_object_bytes":65536 | "object_bytes":[65536],"metadata_bytes":[64,128],"weights":[1],"large_object_bytes":65536 | sizes.metadata_bytes: differs in length from sizes.object_bytes
{"kind" | {"":1,"kind" | "": the key is unknown
{"kind" | {"rates.concurrency":1,"kind" | "rates.concurrency": the key is unknown
{"kind" | {"a\nb":1,"kind" | "a\nb": the key is unknown
"object_bytes":[4096, | "object_bytes":[0, | sizes.object_bytes[0]: is not an integer from 1 to 18446744073709551615
"metadata_bytes":[64,128] | "metadata_bytes":[64] | sizes.metadata_bytes: differs in length from sizes.object_bytes
"weights":[3,1] | "weights":[3,1,1] | sizes.weights: differs in length from sizes.object_bytes
"weights":[3,1] | "weights":[0,0] | sizes.weights: do not sum to a value from 1 to 4294967296
"weights":[3,1] | "weights":[3,-1] | sizes.weights[1]: is not an integer from 0 to 18446744073709551615
"weights":[3,1] | "weights":3 | sizes.weights: is not an array
"large_object_bytes":65536 | "large_object_bytes":8192 | sizes.large_object_bytes: is none of sizes.object_bytes
"keys":"uniform" | "keys":"zipf" | sizes.keys: names "zipf"; the generator holds uniform
"keys":"uniform" | "keys":true | sizes.keys: is not a string
"rates":{ | "rates":null,"r":{ | r: the key is unknown
"concurrency":4 | "concurrency":4.0 | rates.concurrency: is not an integer from 1 to 1024
"raw_flush":false | "raw_flush":0 | rates.raw_flush: is not a boolean
"steady_s":10 | "steady_s":"10" | durations.steady_s: is not an integer from 1 to 86400
"seeds":[1,2] | "seeds":[] | seeds: is empty
"seeds":[1,2] | "seeds":[2,2] | seeds[1]: repeats an earlier item
"seeds":[1,2] | "seeds":1 | seeds: is not an array
"sha256":"{zeros}" | "sha256":1 | inputs[0].sha256: is not a string
"metadata_bytes":[64, | "metadata_bytes":[-1, | sizes.metadata_bytes[0]: is not an integer from 0 to 18446744073709551615
"large_object_bytes":65536 | "large_object_bytes":0 | sizes.large_object_bytes: is not an integer from 1 to 18446744073709551615
"durations":{"steady_s":10,"saturation_s":5,"restart_span_s":20,"refill_cap_s":60} | "durations":1 | durations: is not an object
"rates":{"concurrency":4,"requests_per_second":50,"miss_share":0.125,"raw_flush":false} | "rates":[] | rates: is not an object
"inputs":[{"path":"a.rs","sha256":"{zeros}"}] | "inputs":[{}] | inputs[0].path: the key is missing
"#;

#[test]
fn each_refusal_names_the_path_of_its_key() {
    let many = vec!["1"; CLASSES_MAX + 1].join(",");
    for case in REFUSALS.lines().filter(|line| !line.is_empty()) {
        let [from, to, expected] = case.split('|').map(str::trim).collect::<Vec<_>>()[..] else {
            panic!("{case:?} holds three parts");
        };
        let to = to.replace("{many}", &many).replace("{zeros}", ZEROS);
        let text = changed(&from.replace("{zeros}", ZEROS), &to);
        let refusal = Workload::read(text.as_bytes()).expect_err(case);
        assert_eq!(refusal.to_string(), expected, "{case}");
    }
    assert_eq!(refused("[]"), (String::new(), Problem::Type("an object")));
}

#[test]
fn bytes_the_reader_refuses_are_refused_whole_with_no_path() {
    for text in [
        format!("{}{{}}", base()),
        changed("\"volume_gib\":8", "\"volume_gib\":8,\"volume_gib\":8"),
        changed("\"ebs\"", "\"\u{0}\""),
    ] {
        let (path, problem) = refused(&text);
        assert_eq!(path, "");
        assert!(matches!(problem, Problem::Unreadable(_)), "{problem:?}");
    }
}

#[test]
fn a_kind_reads_as_1_to_32_bytes_of_lower_case_letters_digits_and_hyphens() {
    let workload = Workload::read(base().as_bytes()).expect("ebs reads");
    assert_eq!(workload.kind(), "ebs");
    let longest = format!("ebs-{}", "a1".repeat(14));
    assert_eq!(longest.len(), 32);
    let text = changed("\"kind\":\"ebs\"", &format!("\"kind\":\"{longest}\""));
    let workload = Workload::read(text.as_bytes()).expect("a kind of 32 bytes reads");
    assert_eq!(workload.kind(), longest);
    for kind in ["a", "7", "-", "1-ebs", "-ebs"] {
        let text = changed("\"kind\":\"ebs\"", &format!("\"kind\":\"{kind}\""));
        let workload = Workload::read(text.as_bytes())
            .unwrap_or_else(|refusal| panic!("the kind {kind:?} reads: {refusal}"));
        assert_eq!(workload.kind(), kind);
    }
    for kind in [
        format!("{longest}b"),
        "eBs".to_owned(),
        "e bs".to_owned(),
        "e_bs".to_owned(),
        "e.bs".to_owned(),
        "\u{e9}bs".to_owned(),
        "e\\\"bs".to_owned(),
        "e\\u0001bs".to_owned(),
    ] {
        let text = changed("\"kind\":\"ebs\"", &format!("\"kind\":\"{kind}\""));
        assert_eq!(
            refused(&text),
            ("kind".to_owned(), Problem::Kind),
            "{kind:?}"
        );
    }
}

fn composed(member: &str) -> String {
    changed(
        "\"seeds\":[1,2]}",
        &format!("\"seeds\":[1,2],\"composition\":{member}}}"),
    )
}

const COMPOSITION: &str = r#"{"retired_units":531,"invalidate_share":0.01,"replace_share":0.125,"attach_budget_bytes":536870912}"#;

#[test]
fn a_file_reads_with_no_composition_and_with_one_reads_its_four_figures() {
    let absent = Workload::read(base().as_bytes()).expect("the base reads");
    assert_eq!(absent.composition(), None);
    let workload = Workload::read(composed(COMPOSITION).as_bytes()).expect("the member reads");
    let composition = workload.composition().expect("the file holds the member");
    assert_eq!(composition.retired_units(), 531);
    let shares = [composition.invalidate_share(), composition.replace_share()];
    let parts = shares.map(|share| (share.numerator(), share.denominator()));
    assert_eq!(parts, [(1, 100), (125, 1000)]);
    assert_eq!(composition.attach_budget_bytes(), 1 << 29);
    assert_eq!(workload.seeds(), absent.seeds());
}

#[test]
fn a_composition_admits_its_edges_and_refuses_one_past_them() {
    let with = |from: &str, to: &str| {
        assert_eq!(COMPOSITION.matches(from).count(), 1, "{from:?} stands once");
        composed(&COMPOSITION.replacen(from, to, 1))
    };
    let read = |text: String| {
        let workload = Workload::read(text.as_bytes());
        workload.map(|workload| workload.composition().expect("the member"))
    };
    let path = |key: &str| format!("composition.{key}");
    for (units, admitted) in [
        ("1", true),
        ("4294967295", true),
        ("0", false),
        ("4294967296", false),
    ] {
        let read = read(with(
            "\"retired_units\":531",
            &format!("\"retired_units\":{units}"),
        ));
        assert_eq!(read.is_ok(), admitted, "retired_units {units}");
        if let Err(refusal) = read {
            let range = Problem::Range {
                low: 1,
                high: u64::from(u32::MAX),
            };
            assert_eq!(
                (refusal.path(), refusal.problem()),
                (path("retired_units").as_str(), &range)
            );
        }
    }
    for (bytes, admitted) in [
        ("268435456", true),
        ("4294967296", true),
        ("134217728", false),
        ("8589934592", false),
        ("402653184", false),
        ("536870913", false),
        ("\"536870912\"", false),
        ("0.5", false),
    ] {
        let from = "\"attach_budget_bytes\":536870912";
        let read = read(with(from, &format!("\"attach_budget_bytes\":{bytes}")));
        assert_eq!(read.is_ok(), admitted, "attach_budget_bytes {bytes}");
        if let Err(refusal) = read {
            let expected = (path("attach_budget_bytes"), Problem::Budget);
            assert_eq!(
                (refusal.path().to_owned(), refusal.problem().clone()),
                expected
            );
        }
    }
    let shares = |invalidate: &str, replace: &str| {
        let text = with(
            "\"invalidate_share\":0.01",
            &format!("\"invalidate_share\":{invalidate}"),
        );
        text.replacen(
            "\"replace_share\":0.125",
            &format!("\"replace_share\":{replace}"),
            1,
        )
    };
    for (invalidate, replace) in [
        ("0", "0"),
        ("0.5", "0.5"),
        ("0.999999999", "0.000000001"),
        ("0.25", "0.750"),
    ] {
        assert!(
            read(shares(invalidate, replace)).is_ok(),
            "{invalidate} and {replace} sum to at most 1"
        );
    }
    for (invalidate, replace) in [
        ("0.5", "0.51"),
        ("0.999999999", "0.000000002"),
        ("0.9", "0.9"),
    ] {
        let refusal = read(shares(invalidate, replace)).expect_err("a sum above 1 is refused");
        let expected = (path("replace_share"), Problem::Shares);
        assert_eq!(
            (refusal.path().to_owned(), refusal.problem().clone()),
            expected
        );
    }
    for (key, value) in [
        ("invalidate_share", "1"),
        ("replace_share", "1.0"),
        ("invalidate_share", "\"0.1\""),
    ] {
        let from = match key {
            "invalidate_share" => "\"invalidate_share\":0.01",
            _ => "\"replace_share\":0.125",
        };
        let refusal = read(with(from, &format!("\"{key}\":{value}"))).expect_err("no share");
        assert_eq!(
            (refusal.path().to_owned(), refusal.problem().clone()),
            (path(key), Problem::Share)
        );
    }
}

#[test]
fn a_composition_of_another_form_is_refused_by_its_member() {
    let text = |member: &str| composed(member);
    assert_eq!(
        refused(&text("531")),
        ("composition".to_owned(), Problem::Type("an object"))
    );
    assert_eq!(
        refused(&text("null")),
        ("composition".to_owned(), Problem::Type("an object"))
    );
    let extra = COMPOSITION.replacen('{', "{\"low_units\":1004,", 1);
    assert_eq!(
        refused(&text(&extra)),
        ("composition.low_units".to_owned(), Problem::Unknown)
    );
    for key in [
        "retired_units",
        "invalidate_share",
        "replace_share",
        "attach_budget_bytes",
    ] {
        let members: Vec<&str> = COMPOSITION[1..COMPOSITION.len() - 1].split(',').collect();
        let kept: Vec<&str> = members
            .into_iter()
            .filter(|member| !member.contains(key))
            .collect();
        assert_eq!(kept.len(), 3, "{key}");
        let lacking = format!("{{{}}}", kept.join(","));
        assert_eq!(
            refused(&text(&lacking)),
            (format!("composition.{key}"), Problem::Missing)
        );
    }
    let misplaced = changed(
        "\"raw_flush\":false",
        &format!("\"raw_flush\":false,\"composition\":{COMPOSITION}"),
    );
    assert_eq!(
        refused(&misplaced),
        ("rates.composition".to_owned(), Problem::Unknown)
    );
    let refusal = Workload::read(composed(&COMPOSITION.replace("536870912", "3")).as_bytes());
    assert_eq!(
        refusal.expect_err("a budget of 3 bytes").to_string(),
        "composition.attach_budget_bytes: is not a power of two from 268435456 to 4294967296"
    );
    let refusal = Workload::read(composed(&COMPOSITION.replace("0.125", "0.995")).as_bytes());
    assert_eq!(
        refusal.expect_err("shares of 1.005").to_string(),
        "composition.replace_share: sums with invalidate_share to more than 1"
    );
}

const SHAPE: &str = r#"{"read_ops": 8, "read_commands": 3, "read_ahead": 0, "buffer_bytes": 8192, "table_depth": 5, "metadata_commands": 1}"#;

fn shape_refused(text: &str) -> (String, Problem) {
    let refusal = Shape::read(text.as_bytes()).expect_err("the shape record is refused");
    (refusal.path().to_owned(), refusal.problem().clone())
}

fn shape_with(from: &str, to: &str) -> String {
    assert_eq!(SHAPE.matches(from).count(), 1, "{from:?} stands once");
    SHAPE.replacen(from, to, 1)
}

#[test]
fn a_shape_record_reads_its_six_members_and_the_digest_of_its_bytes() {
    let shape = Shape::read(SHAPE.as_bytes()).expect("the record reads");
    let read = (
        shape.read_ops(),
        shape.read_commands(),
        shape.read_ahead(),
        shape.buffer_bytes(),
        shape.table_depth(),
        shape.metadata_commands(),
    );
    assert_eq!(read, (8, 3, 0, 8192, 5, 1));
    assert_eq!(shape.sha256(), sha256::hex(SHAPE.as_bytes()));
    let spaced = format!("{SHAPE}\n");
    let other = Shape::read(spaced.as_bytes()).expect("white space behind the object reads");
    assert_ne!(other.sha256(), shape.sha256());
    let most = concat!(
        r#"{"read_ops": 4294967295, "read_commands": 4294967295, "read_ahead": 255, "#,
        r#""buffer_bytes": 4294967295, "table_depth": 65535, "metadata_commands": 4294967295}"#
    );
    let most = Shape::read(most.as_bytes()).expect("each type's largest value reads");
    assert_eq!((most.read_ahead(), most.table_depth()), (255, 65535));
    assert_eq!(most.metadata_commands(), u32::MAX);
}

#[test]
fn a_shape_record_of_another_form_is_refused_by_its_member() {
    let range = |high: u64| Problem::Range { low: 0, high };
    let cases: [(String, &str, Problem); 10] = [
        (shape_with("8,", "8.0,"), "read_ops", range(u32::MAX.into())),
        (shape_with("8,", "-8,"), "read_ops", range(u32::MAX.into())),
        (
            shape_with("8,", "\"8\","),
            "read_ops",
            range(u32::MAX.into()),
        ),
        (
            shape_with("3,", "1e0,"),
            "read_commands",
            range(u32::MAX.into()),
        ),
        (
            shape_with("\"read_ahead\": 0", "\"read_ahead\": 256"),
            "read_ahead",
            range(255),
        ),
        (
            shape_with("8192", "4294967296"),
            "buffer_bytes",
            range(u32::MAX.into()),
        ),
        (shape_with("5,", "65536,"), "table_depth", range(65535)),
        (
            shape_with("1}", "4294967296}"),
            "metadata_commands",
            range(u32::MAX.into()),
        ),
        (shape_with("1}", "1, \"cap\": 4}"), "cap", Problem::Unknown),
        (
            shape_with("\"read_ahead\": 0, ", ""),
            "read_ahead",
            Problem::Missing,
        ),
    ];
    for (text, path, problem) in cases {
        assert_eq!(shape_refused(&text), (path.to_owned(), problem), "{text}");
    }
    assert_eq!(
        shape_refused("[]"),
        (String::new(), Problem::Type("an object"))
    );
    for text in [
        "",
        "{",
        "{\"read_ops\": 8, \"read_ops\": 8}",
        "{} {}",
        "\u{feff}{}",
    ] {
        let (path, problem) = shape_refused(text);
        assert!(
            path.is_empty() && matches!(problem, Problem::Unreadable(_)),
            "{text:?}"
        );
    }
    let repeated = shape_with("1}", "1, \"read_ops\": 8}");
    assert!(matches!(shape_refused(&repeated).1, Problem::Unreadable(_)));
}

fn ebs_full() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../verification/measurement/targets/workload-ebs-full.json"
    );
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("the workload file {path}: {:?}", error.kind()))
}

#[test]
fn the_full_volume_ebs_workload_reads_its_population_and_its_composition_as_written() {
    let workload = Workload::read(ebs_full().as_bytes()).expect("the full-volume workload reads");
    assert_eq!((workload.kind(), workload.volume_gib()), ("ebs", 64));
    assert_eq!(workload.population_objects(), 978_469);
    let composition = workload.composition().expect("the file holds the member");
    assert_eq!(composition.retired_units(), 531);
    let shares = [composition.invalidate_share(), composition.replace_share()];
    let parts = shares.map(|share| (share.numerator(), share.denominator()));
    assert_eq!(parts, [(1, 100), (1, 100)]);
    assert_eq!(composition.attach_budget_bytes(), 1 << 29);
}
