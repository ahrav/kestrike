use std::ffi::OsString;

use super::super::super::cell::exercise::{composing, open_record, start_record};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::{OpenRecord, Opened, Shape};
use super::super::super::cell::rules::Composition;
use super::super::super::cell::state;
use super::super::commands_tests::{FIRST_BOOT, based};
use super::super::owner_tests::shape;
use super::form::{Block, Form, Tag, UNIT, extents, lodged, next, same, shortened};
use crate::bind::authority_tests::owner_setup;

/// The words of the three forms are the ticks of the gate command's variable: an unset and an empty variable arm
/// nothing, and any other word is refused with the value and the three words.
#[test]
fn each_word_names_its_form_and_another_word_is_refused_with_the_three() {
    let read = |word: Option<&'static str>| {
        Form::read(&move |name: &str| {
            let set = word.filter(|_| name == "KESTRIKE_CELL_TAKEOVER");
            set.map(OsString::from)
        })
    };
    let read = |words: &[Option<&'static str>]| -> Vec<_> {
        words.iter().map(|word| read(*word)).collect()
    };
    assert_eq!(
        read(&[
            None,
            Some(""),
            Some("self"),
            Some("foreign"),
            Some("refused")
        ]),
        [
            Ok(None),
            Ok(None),
            Ok(Some(Form::Own)),
            Ok(Some(Form::Foreign)),
            Ok(Some(Form::Refused)),
        ]
    );
    for word in ["Self", "self ", "own", "1"] {
        let refused = format!("KESTRIKE_CELL_TAKEOVER: {word}: one of self, foreign, refused");
        assert_eq!(read(&[Some(word)]), [Err(refused)]);
    }
}

/// The named extents are the four units directly below the owner's bytes, and an armed shape ends where the first
/// begins. The numbers are worked by hand for 64 MiB, 67,108,864 bytes.
#[test]
fn an_armed_shape_ends_where_the_first_of_four_named_extents_begins() {
    assert_eq!(shape().bytes, 67_108_864);
    assert_eq!(
        extents(67_108_864),
        [67_092_480, 67_096_576, 67_100_672, 67_104_768]
    );
    let bytes = |given, bytes| {
        let shape = Shape { bytes, ..shape() };
        shortened(shape, given).map(|shape| shape.bytes)
    };
    assert_eq!(bytes(None, 67_108_864), Ok(67_108_864));
    for form in [Form::Own, Form::Foreign, Form::Refused] {
        assert_eq!(bytes(Some(form), 67_108_864), Ok(67_092_480), "{form:?}");
    }
    let full = "the takeover: the named extents fill the owner's bytes".to_owned();
    assert_eq!(bytes(Some(Form::Own), 16_384), Err(full.clone()));
    assert_eq!(bytes(Some(Form::Own), 4_096), Err(full));
}

/// A block is one word of 32 bytes, 128 times: the tag in eight bytes, then the session, the extent and the
/// sequence, each a little-endian number of eight.
#[test]
fn a_block_repeats_its_word_of_tag_session_extent_and_sequence() {
    let block = Block {
        tag: Tag::Pending,
        session: 0x0102_0304_0506_0708,
        extent: 3,
        sequence: 0x0a0b,
    };
    let word: [u8; 32] = [
        b'p', b'e', b'n', b'd', b'i', b'n', b'g', 0, 8, 7, 6, 5, 4, 3, 2, 1, 3, 0, 0, 0, 0, 0, 0,
        0, 0x0b, 0x0a, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(UNIT, 4_096);
    assert_eq!(block.bytes(), word.repeat(128));
}

/// The open record of an accepted start 1.
fn accepted(base: &Base) -> String {
    let opened = OpenRecord {
        open: Opened::Cold,
        reason_code: "opened fresh".to_owned(),
        reason: None,
        stop: None,
        generation: Some(1),
        session: Some((1 << 32) | 2),
        owner_file: false,
        fallback: false,
        unproven: false,
        cut: None,
    };
    let words = composing(Composition::Cache { named: None });
    let record = open_record(base, 1, &opened);
    drop(words);
    record
}

/// Every start of a cycle takes the word of the first accepted one: a tenure over the longer shape could place an
/// object in the extents that another start's disk writes. Each start but the first is held to it, whether the
/// earlier one was given a form or none.
#[test]
fn a_start_takes_the_form_of_the_accepted_start_it_stands_behind_or_is_refused() {
    let forms = [None, Some(Form::Own), Some(Form::Foreign)];
    for first in forms {
        let setup = owner_setup();
        let base = based(&setup.state);
        for form in forms {
            assert_eq!(next(&base, form), Ok(()), "a first start of {form:?}");
        }
        lodged(&base, 1, first).unwrap();
        assert_eq!(lodged(&base, 1, first), Ok(()), "the start's own record");
        let start = start_record(&base, 1, FIRST_BOOT, (1_000_000, None, None), true);
        state::publish(&base.state, "cell-start.1", start.as_bytes()).unwrap();
        state::publish(&base.state, "cell-open.1", accepted(&base).as_bytes()).unwrap();
        for second in forms {
            let held = [same(&base, 2, second), next(&base, second)];
            if first == second {
                assert_eq!(held, [Ok(()), Ok(())], "{first:?} behind itself");
                continue;
            }
            let word = |form: Option<Form>| form.map_or("no form", Form::word);
            let why = format!(
                "KESTRIKE_CELL_TAKEOVER: start 1 of the cycle was given {}, and a start behind it takes the \
                 same: it is given {}",
                word(first),
                word(second)
            );
            assert_eq!(held, [Err(why.clone()), Err(why)]);
        }
    }
}
