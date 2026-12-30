//! The command line reader's tests feed it native argument strings, the form `std::env::args_os` gives.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;

use crate::{Parsed, parsed};

fn line(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

#[test]
fn a_build_reads_its_recipe_alone_or_behind_the_survey_flag() {
    let recipe = PathBuf::from("recipe.md");
    assert_eq!(
        parsed(line(&["build", "recipe.md"])),
        Ok(Parsed::Build {
            recipe: recipe.clone(),
            survey: false
        })
    );
    assert_eq!(
        parsed(line(&["build", "--survey", "recipe.md"])),
        Ok(Parsed::Build {
            recipe,
            survey: true
        })
    );
    assert!(parsed(line(&["build"])).is_err());
    assert!(parsed(line(&["build", "--other", "recipe.md"])).is_err());
}

#[test]
fn verify_reads_its_four_options_and_a_word_that_is_no_command_is_refused() {
    let options = [
        "--inputs",
        "campaign-perf/bench",
        "--bytes",
        "4096",
        "--seed",
        "2",
        "--limit-s",
        "60",
    ];
    let words = |command: &str| {
        let mut words = line(&[command]);
        words.extend(line(&options));
        words
    };
    let read = crate::measuring::Options {
        inputs: "campaign-perf/bench".to_owned(),
        bytes: 4096,
        seed: 2,
        limit_s: 60,
        whole: false,
    };
    assert_eq!(parsed(words("verify")), Ok(Parsed::Verify(read)));
    assert!(parsed(words("judge")).is_err());
    assert!(parsed(line(&["judge", "recipe.md"])).is_err());
    assert!(parsed(Vec::new()).is_err());
}

#[test]
fn a_token_outside_utf8_is_a_usage_refusal_and_a_recipe_keeps_its_bytes() {
    let foreign = OsString::from_vec(vec![0xff]);
    let mut words = line(&[
        "verify",
        "--inputs",
        "a",
        "--bytes",
        "1",
        "--seed",
        "1",
        "--limit-s",
    ]);
    words.push(foreign.clone());
    assert!(parsed(words).is_err_and(|refusal| refusal.contains("UTF-8")));
    assert!(parsed(vec![foreign.clone()]).is_err());
    let mut build = line(&["build"]);
    build.push(foreign.clone());
    assert_eq!(
        parsed(build),
        Ok(Parsed::Build {
            recipe: PathBuf::from(foreign),
            survey: false
        })
    );
}
