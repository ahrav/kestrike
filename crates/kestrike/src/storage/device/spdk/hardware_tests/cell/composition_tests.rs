use super::composition::played;
use super::inputs::Workload;
use super::inputs_tests::{admitted, given};
use super::measure::cell_checked;
use super::measure_tests::on_low_cpus;
use super::owner_tests::Scratch;

const PLAIN: &str = include_str!("fixtures/workload.json");
const COMPOSITION: &str = ",
  \"composition\": {
    \"retired_units\": 150,
    \"invalidate_share\": 0,
    \"replace_share\": 0,
    \"attach_budget_bytes\": 268435456
  }";

fn composed(member: &str) -> String {
    let end = PLAIN.rfind("\n}").expect("the file's closing brace");
    format!("{}{member}{}", &PLAIN[..end], &PLAIN[end..])
}

#[test]
fn a_composed_file_gives_the_text_less_its_member_and_a_share_above_0_is_refused_by_its_key() {
    assert_eq!(played(PLAIN.as_bytes()), Ok(None));
    let text = composed(COMPOSITION);
    assert!(Workload::parse(text.as_bytes()).is_err());
    assert_eq!(played(text.as_bytes()), Ok(Some(PLAIN.to_owned())));
    for key in ["invalidate_share", "replace_share"] {
        let shared = COMPOSITION.replace(&format!("\"{key}\": 0"), &format!("\"{key}\": 0.05"));
        let refused = played(composed(&shared).as_bytes()).expect_err("a share above 0");
        let named = format!("composition.{key}: is above 0, ");
        assert!(refused.starts_with(&named), "{refused}");
    }
    let odd = COMPOSITION.replace("268435456", "268435457");
    assert!(played(composed(&odd).as_bytes()).is_err());
}

super::binding::head_form! {
#[test]
fn a_composed_file_is_admitted_beside_the_words_of_the_played_road_alone() {
    let scratch = Scratch::new();
    let whole = given(&admitted(&scratch), &[("CLASS", "characterization")]);
    let path = scratch.path().join("composed.json");
    let owned = |text: &str| text.replace("made-warm", "nvme");
    std::fs::write(&path, owned(&composed(COMPOSITION))).expect("the composed file");
    let path = path.to_str().expect("a path in UTF-8");
    let checked = |changes: &[(&str, &str)]| {
        let changed = given(&whole, changes);
        on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let road = [("OWNER", "product"), ("PLAYS", "flood:611")];
    let trimmed = ("SINCE_TRIM_BYTES", "0");
    let (seed, plain) = (("SEED", "34"), scratch.path().join("plain.json"));
    std::fs::write(&plain, owned(PLAIN)).expect("the plain file");
    let plain = plain.to_str().expect("a path in UTF-8");
    let full =
        checked(&[road[0], road[1], trimmed, seed, ("WORKLOAD", path)]).expect("the composed file");
    assert_eq!((full.plan.full, full.inputs.composed), (true, true));
    let fresh =
        checked(&[road[0], road[1], trimmed, seed, ("WORKLOAD", plain)]).expect("the plain file");
    assert_eq!((fresh.plan.full, fresh.inputs.composed), (false, false));
    let alone = "KESTRIKE_CELL_PLAYS: a word beside KESTRIKE_CELL_OWNER=product alone";
    for (words, named) in [
        (&[][..], "composition"),
        (&[road[0], trimmed], "composition"),
        (&road[1..], alone),
    ] {
        let words = [words, &[seed, ("WORKLOAD", path)]].concat();
        let refused = checked(&words)
            .err()
            .expect("the member is no key of a plain file");
        assert!(refused.contains(named), "{refused}");
    }
}
}

/// The file's 978,469 keys pass the attach budget that the cell's own tenure takes for a file with no member.
#[test]
fn the_full_volume_s_file_is_admitted_on_hdd_for_the_product_s_owner() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let file = root.join("verification/measurement/targets/workload-ebs-full.json");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|why| panic!("{file:?}: {why}"));
    let text = ["invalidate_share", "replace_share"]
        .iter()
        .fold(text, |text, key| {
            let stated = format!("\"{key}\": 0.01");
            assert_eq!(text.matches(&stated).count(), 1, "{key}");
            text.replace(&stated, &format!("\"{key}\": 0"))
        });
    let scratch = Scratch::new();
    let whole = given(&admitted(&scratch), &[("CLASS", "characterization")]);
    let path = scratch.path().join("full.json");
    let bytes = (64_u64 << 30).to_string();
    let named = text.replace("\"kind\": \"ebs\"", "\"kind\": \"hdd\"");
    std::fs::write(&path, named).expect("the full volume's file");
    let changed = given(
        &whole,
        &[
            ("OWNER", "product"),
            ("PLAYS", "flood:611"),
            ("SINCE_TRIM_BYTES", "0"),
            ("SEED", "1"),
            ("BYTES", &bytes),
            ("WORKLOAD", path.to_str().expect("a path in UTF-8")),
        ],
    );
    let checked = on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)));
    let checked = checked.unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        (checked.plan.full, checked.plan.population),
        (true, 978_469)
    );
}
