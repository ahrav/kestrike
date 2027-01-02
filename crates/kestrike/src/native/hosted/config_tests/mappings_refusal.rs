//! The printed forms of a refused mappings path, and the kind of the one refusal the configuration's own check makes.
//!
//! The `Display` form of a [`MappingsRefusal`] and the `Debug` form of the [`ConfigError::Mappings`] that holds it are held to the ones the standard library gives the sentence as a string and a variant that holds that string, under a width and a precision as well as without.

use std::path::PathBuf;

use super::super::config::{ConfigError, MappingsKind, MappingsRefusal};
use super::config;

/// A refusal prints as its sentence prints: a caller that pads or cuts the refusal, as `{refusal:>120}` and `{refusal:.40}` do, gets the padding and the cut that the sentence as a string gets. The error's `Debug` form is the one a variant that holds the sentence as a string derives, plain and pretty, and the error's line is the field and the sentence whatever width its caller names.
///
/// The case rejects a `Display` that writes the sentence past the formatter's width and precision, and a `Debug` that names the kind or writes the sentence unquoted.
#[test]
fn a_refused_mappings_path_prints_as_its_sentence_prints_under_a_width_and_a_precision() {
    /// A variant that holds the sentence as a string: its derived `Debug` form is the one the error's is held to.
    #[derive(Debug)]
    enum Held {
        Mappings(String),
    }
    let sentence = "\"kestrike/mappings\" is no absolute path of a `mappings` file".to_owned();
    let refusal = MappingsRefusal::new(MappingsKind::Path, sentence.clone());
    let error = ConfigError::Mappings(refusal.clone());
    let held = Held::Mappings(sentence.clone());

    assert_eq!(format!("{refusal}"), sentence, "plain");
    let padded = format!("{refusal:>72}");
    assert_eq!(padded, format!("{sentence:>72}"), "a width");
    assert_eq!(padded.len(), 72, "a width pads the sentence");
    assert!(padded.starts_with(' ') && padded.ends_with(&sentence));
    let cut = format!("{refusal:.19}");
    assert_eq!(cut, format!("{sentence:.19}"), "a precision");
    assert_eq!(
        cut, "\"kestrike/mappings\"",
        "a precision cuts the sentence"
    );
    let both = format!("{refusal:-<24.19}");
    assert_eq!(both, format!("{sentence:-<24.19}"), "both");
    assert_eq!(
        both, "\"kestrike/mappings\"-----",
        "a cut sentence is padded"
    );

    assert_eq!(format!("{refusal:?}"), format!("{sentence:?}"));
    assert_eq!(format!("{error:?}"), format!("{held:?}"), "plain");
    assert_eq!(format!("{error:#?}"), format!("{held:#?}"), "pretty");
    assert_eq!(format!("{error:>72?}"), format!("{held:>72?}"), "a width");
    assert_eq!(
        format!("{error:.19?}"),
        format!("{held:.19?}"),
        "a precision"
    );
    assert_eq!(
        format!("{error:-<24.19?}"),
        format!("{held:-<24.19?}"),
        "both"
    );
    let line = format!("mappings: {sentence}");
    for printed in [
        format!("{error}"),
        format!("{error:>72}"),
        format!("{error:.19}"),
        format!("{error:-<24.19}"),
    ] {
        assert_eq!(printed, line, "the error's line names its field first");
    }
}

/// The configuration's own check refuses a mappings path that is relative, and an absolute one whose last name is not `mappings`, as `Path`, with the path in the sentence and `mappings` as the field of the printed line.
///
/// The case rejects a check that names another kind for a path of the wrong form, and one whose sentence or line leaves the path out.
#[test]
fn a_path_of_the_wrong_form_is_refused_as_path_with_the_path_in_its_line() {
    for path in ["kestrike/mappings", "/var/lib/kestrike/inventory"] {
        let mut wrong = config();
        wrong.mappings = PathBuf::from(path);
        let refused = wrong.engine_bytes_needed().err();
        let Some(ConfigError::Mappings(refusal)) = &refused else {
            panic!("{path}: refused as the mappings': {refused:?}");
        };
        assert_eq!(refusal.kind(), MappingsKind::Path, "{path}");
        let sentence = format!("\"{path}\" is no absolute path of a `mappings` file");
        assert_eq!(refusal.sentence(), sentence);
        let line = refused.map(|error| error.to_string());
        assert_eq!(line, Some(format!("mappings: {sentence}")));
    }
}
