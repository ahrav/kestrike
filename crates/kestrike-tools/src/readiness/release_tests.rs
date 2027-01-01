//! The reader of a release's text takes the one print alone. [`LISTED`], with two complete builds, is
//! the file that the cache crate's case of `release_text` compares with its own print. Each row turns
//! it in one place, and the digests are what `sha256sum` prints.

use std::fs;

use super::{FAMILIES, Release, Schema};
use crate::hit_gate::test_support::top;
use crate::paths::tests::Scratch;

const LISTED: &str =
    include_str!("../../../kestrike/src/failover/wave_decision_examples/release.txt");

fn read(text: &str) -> Result<Release, String> {
    let schema = Schema::read(&top()).expect("the checkout declares a release");
    under(&schema, text.as_bytes())
}

fn under(schema: &Schema, data: &[u8]) -> Result<Release, String> {
    Release::read(data, "release file", schema).map_err(|why| why.sentence().to_string())
}

fn turned(from: &str, to: &str) -> String {
    assert!(LISTED.contains(from), "{from:?}");
    LISTED.replacen(from, to, 1)
}

#[test]
fn a_release_s_text_reads_with_its_complete_format_sets_and_without() {
    let listed = Release {
        id: 1,
        target: "1e".repeat(32),
        colors: vec![1, 2],
        sha256: "c44077731988e979f6b24734e9c973917a19d382065cfa4508e1e5f0438bdf68".to_owned(),
    };
    assert_eq!(read(LISTED), Ok(listed.clone()));
    let bare = Release {
        sha256: "fb1d33cf85553aa9cb4b48988e4a6e963f4a3c6619724097f958cf9a0d54e3a0".to_owned(),
        ..listed
    };
    let end = LISTED.find("format-set").expect("the text lists a set");
    assert_eq!(read(&LISTED[..end]), Ok(bare));
}

#[test]
fn a_release_s_text_in_another_form_is_refused() {
    let (older, own) = ("0d".repeat(32), "1e".repeat(32));
    let (shard, volume) = (
        "family=ShardRecord reads=0-1 writes=1-1\n",
        "family=VolumeRecord reads=0-2 writes=2-2\n",
    );
    let last = "family=SuffixBound reads=26-29 writes=27-28\n";
    let rows = [
        ("another form", turned("release=1", "release=2")),
        ("no text", String::new()),
        ("a leading zero", turned("\nrelease=1", "\nrelease=01")),
        ("a sign", turned("\nrelease=1", "\nrelease=+1")),
        (
            "an id past 64 bits",
            turned("\nrelease=1", "\nrelease=18446744073709551616"),
        ),
        ("an uppercase digit", turned("target=1e", "target=1E")),
        ("a short digest", turned("=22", "=")),
        (
            "a policy past 32 bits",
            turned("policy=1", "policy=4294967296"),
        ),
        ("an absent line", turned("policy=1\n", "")),
        ("no color", turned("=1,2\n", "=\n")),
        ("a color past 16 bits", turned("=1,2\n", "=1,65536\n")),
        ("a space between colors", turned("=1,2\n", "=1, 2\n")),
        ("a carriage return", turned("=1,2\n", "=1,2\r\n")),
        ("a further line", turned("format", "note=1\nformat")),
        ("a partial list", turned(volume, "")),
        ("a partial list at its end", LISTED.replace(last, "")),
        (
            "two rows exchanged",
            turned(&format!("{shard}{volume}"), &format!("{volume}{shard}")),
        ),
        (
            "a family that the gate has not",
            turned("=Census", "=Censor"),
        ),
        (
            "a further family",
            format!("{LISTED}family=Other reads=1-1 writes=1-1\n"),
        ),
        ("a family twice", format!("{LISTED}{last}")),
        (
            "writes above the reads",
            turned("reads=0-4 writes=4-4", "reads=0-4 writes=4-5"),
        ),
        (
            "writes below the reads",
            turned("reads=4-7 writes=5-6", "reads=4-7 writes=3-6"),
        ),
        (
            "writes from high to low",
            turned("writes=5-6", "writes=6-5"),
        ),
        ("a range's leading zero", turned("reads=0-4", "reads=00-4")),
        (
            "a build that is no digest",
            turned(&older, &"0D".repeat(32)),
        ),
        ("sets out of order", turned(&older, &"ff".repeat(32))),
        ("one build twice", turned(&older, &own)),
        ("no last line feed", LISTED.trim_end().to_owned()),
        ("a line behind the last row", format!("{LISTED}\n")),
    ];
    let refusal = "the release file is not the text that release_text of \
                   crates/kestrike/src/failover/rollout/decision.rs gives for a release, each \
                   format set with the 26 families of \
                   crates/kestrike/src/failover/rollout/formats.rs in their order; \
                   crates/kestrike/src/failover/wave_decision_examples/release.txt is such a text";
    for (name, text) in rows {
        assert_eq!(read(&text), Err(refusal.to_owned()), "{name}");
    }
    let schema = Schema::read(&top()).expect("the checkout declares a release");
    for at in [9, LISTED.len()] {
        let mut bytes = LISTED.as_bytes().to_vec();
        bytes.insert(at, 0xFF);
        let refused = under(&schema, &bytes);
        assert_eq!(
            refused,
            Err(refusal.to_owned()),
            "a byte of no text at {at}"
        );
    }
}

/// `MAX_HOSTS` of the gate is 4,096.
#[test]
fn a_color_twice_and_more_colors_than_the_gate_takes_are_refused() {
    let ordering = |colors: &[u32]| {
        let order: Vec<String> = colors.iter().map(u32::to_string).collect();
        read(&turned("=1,2\n", &format!("={}\n", order.join(",")))).map(|_| ())
    };
    let refusal = "the release file orders a color twice, or more than 4096 colors: the gate \
                   refuses either";
    let up_to = |last: u32| (0..=last).collect::<Vec<_>>();
    assert_eq!(ordering(&[2, 5, 2]), Err(refusal.to_owned()));
    assert_eq!(ordering(&up_to(4095)), Ok(()));
    assert_eq!(ordering(&up_to(4096)), Err(refusal.to_owned()));
}

/// The families and the bound are those that the sources of the judged checkout declare.
#[test]
fn a_release_is_held_to_what_the_checkout_s_sources_declare() {
    let scratch = Scratch::new("readiness-release");
    let source = |path: &str, text: &str| {
        let path = scratch.0.join(path);
        fs::create_dir_all(path.parent().expect("a source has a directory"))
            .expect("the directory is made");
        fs::write(path, text).expect("the source is written");
    };
    source(
        "crates/kestrike/src/failover/zone_loop/directory.rs",
        "pub const MAX_HOSTS: usize = 1;\n",
    );
    source(
        FAMILIES,
        "    pub const ALL: [Self; Self::COUNT] = [\n        Self::Census,\n        Self::Link,\n    ];\n",
    );
    let schema = Schema::read(&scratch.0).expect("the made sources read");
    let end = LISTED.find("format-set").expect("the text lists a set");
    let text = format!(
        "{}format-set=1\nexecutable-sha256={}\nfamily=Census reads=1-1 writes=1-1\n\
         family=Link reads=2-2 writes=2-2\n",
        LISTED[..end].replace("=1,2\n", "=1\n"),
        "0d".repeat(32)
    );
    let colors = |text: &str| under(&schema, text.as_bytes()).map(|release| release.colors);
    assert_eq!(colors(&text), Ok(vec![1]));
    let several = colors(&text.replace("=1\nformat", "=1,2\nformat"));
    assert!(several.is_err_and(|why| why.contains("more than 1 colors")));
    assert!(under(&schema, LISTED.as_bytes()).is_err());
    source(FAMILIES, "pub const SOME: [Self; 1] = [Self::Census];\n");
    let undeclared = Schema::read(&scratch.0).err().expect("no list is declared");
    let sentence = format!("{FAMILIES} declares no list ALL of its families");
    assert_eq!(undeclared.sentence().to_string(), sentence);
}
