//! The cases of [`Refusal::reworded`]: the marked fault returns as it came, with the closure not
//! called and no byte asked of the allocator, and every other refusal takes the closure's wording.

use std::cell::Cell;

use super::{Kind, Refusal};
use crate::heap::asked;
use crate::text::{Text, text};

/// The mark goes in and comes out: the closure does not run, so the caller builds no sentence, and
/// the call asks the allocator for no byte.
#[test]
fn a_marked_fault_is_reworded_to_itself_and_its_wording_is_not_called() {
    let called = Cell::new(false);
    let (reworded, bytes) = asked(|| {
        Refusal::unfit().reworded(|refusal| {
            called.set(true);
            Refusal::fault(text!("an input: ", refusal.sentence()))
        })
    });
    assert!(reworded.is_unfit(), "{reworded:?}");
    assert_eq!(reworded, Refusal::unfit());
    assert!(!called.get(), "the wording ran for the mark");
    assert_eq!(bytes, 0, "bytes asked");
}

/// A refusal and a fault that hold a sentence take the wording, and so does a fault with an empty
/// sentence that carries no mark.
#[test]
fn every_other_refusal_takes_the_closures_wording() {
    let named = |refusal: Refusal| Refusal::refused(text!("an input: ", refusal.sentence()));
    for (given, sentence) in [
        (Refusal::refused(Text::from("no file")), "an input: no file"),
        (
            Refusal::fault(Text::from("a failed read")),
            "an input: a failed read",
        ),
        (Refusal::fault(Text::new()), "an input: "),
    ] {
        let reworded = given.reworded(named);
        assert_eq!(reworded.kind(), Kind::Refused);
        assert!(!reworded.is_unfit());
        assert_eq!(reworded.sentence().to_str(), Some(sentence));
    }
}
