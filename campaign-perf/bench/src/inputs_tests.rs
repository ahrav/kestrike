use crate::inputs::{Kind, directory};
use crate::json;

fn kind(text: &str) -> Result<Kind, String> {
    Kind::of(&json::parse(text).expect("the text parses"))
}

#[test]
fn a_workload_states_ebs_nvme_or_hdd_as_its_kind() {
    assert_eq!(kind(r#"{"kind":"ebs"}"#), Ok(Kind::Ebs));
    assert_eq!(kind(r#"{"kind":"nvme","seeds":[1]}"#), Ok(Kind::Nvme));
    assert_eq!(kind(r#"{"kind":"hdd"}"#), Ok(Kind::Hdd));
    for other in ["HDD", "st1", "NVMe", "nvme ", "", "io2"] {
        let refusal = kind(&format!(r#"{{"kind":"{other}"}}"#)).expect_err("refused");
        assert!(refusal.contains(&format!("{other:?}")), "{refusal}");
    }
    for none in ["{}", r#"{"kind":1}"#, r#"["kind"]"#] {
        let refusal = kind(none).expect_err("refused");
        assert!(refusal.contains("no kind"), "{none}: {refusal}");
    }
}

#[test]
fn a_directory_of_inputs_is_a_path_of_plain_names_below_the_root() {
    for named in ["campaign-perf/bench", "campaign-perf/nvme/bench", "a.b_c-1"] {
        assert_eq!(directory(named), Ok(()));
    }
    for refused in [
        "",
        "/campaign-perf/bench",
        "campaign-perf/bench/",
        "campaign-perf//bench",
        "../campaign-perf",
        "campaign-perf/../bench",
        "./campaign-perf",
        "campaign perf",
        "campaign-perf\n",
    ] {
        assert!(directory(refused).is_err(), "{refused:?}");
    }
}
